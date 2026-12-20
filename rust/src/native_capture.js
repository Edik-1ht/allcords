(() => {
  if (location.origin !== 'https://discord.com' || window !== window.top) return;
  const host = window.chrome?.webview;
  const devices = navigator.mediaDevices;
  const original = devices?.getDisplayMedia;
  if (!host || typeof original !== 'function') return;

  let pending = null;
  const sharing = new Map();

  // Diagnostics: remember Discord's peer connections so the stream's real
  // resolution, frame rate, bitrate and encoder can be logged locally.
  const peers = new Set();
  const known = new WeakSet();
  const peerProto = window.RTCPeerConnection?.prototype;
  if (peerProto && typeof peerProto.setLocalDescription === 'function') {
    const setLocal = peerProto.setLocalDescription;
    peerProto.setLocalDescription = function(...args) {
      try { if (!known.has(this)) { known.add(this); peers.add(new WeakRef(this)); } } catch (_) {}
      return setLocal.apply(this, args);
    };
  }
  // WebRTC starts a new stream around 0.2 Mb/s and climbs slowly; until then it
  // sends 320x180. For the connection carrying an Allcords capture only, start the
  // estimate higher. Discord's own maximum bitrate is left untouched.
  const START_KBPS = 2500, MIN_KBPS = 800;
  const sendsCapture = pc => {
    try {
      const tracks = new Set([...sharing.values()].map(current => current.track));
      return pc.getSenders().some(sender => sender.track && tracks.has(sender.track));
    } catch (_) { return false; }
  };
  const raiseStartBitrate = sdp => {
    const sections = sdp.split(/(?=^m=)/m);
    return sections.map(section => {
      if (!section.startsWith('m=video')) return section;
      const lines = section.split('\r\n');
      const payloads = [];
      for (const line of lines) {
        const match = /^a=rtpmap:(\d+) ([\w-]+)\//.exec(line);
        if (match && !/^(rtx|red|ulpfec|flexfec-03)$/i.test(match[2])) payloads.push(match[1]);
      }
      const extra = `x-google-start-bitrate=${START_KBPS};x-google-min-bitrate=${MIN_KBPS}`;
      for (const pt of payloads) {
        const at = lines.findIndex(line => line.startsWith(`a=fmtp:${pt} `));
        if (at >= 0) {
          if (!lines[at].includes('x-google-start-bitrate')) lines[at] += ';' + extra;
        } else {
          const map = lines.findIndex(line => line.startsWith(`a=rtpmap:${pt} `));
          if (map >= 0) lines.splice(map + 1, 0, `a=fmtp:${pt} ${extra}`);
        }
      }
      return lines.join('\r\n');
    }).join('');
  };
  // What the encoder gives up when Discord's bitrate is short follows the rate
  // chosen in Allcords: 60 i/s keeps every frame (fluid), 15 i/s keeps full
  // detail (text), 30 i/s balances both. Discord asks for full detail always,
  // which turns a short bitrate into dropped frames. The bitrate is untouched.
  const degradationFor = track => {
    for (const current of sharing.values()) if (current.track === track) return current.degradation;
    return null;
  };
  const senderProto = window.RTCRtpSender?.prototype;
  const setParams = senderProto?.setParameters;
  if (typeof setParams === 'function') {
    senderProto.setParameters = function(parameters, ...rest) {
      try {
        const wanted = degradationFor(this.track);
        if (wanted && parameters && typeof parameters === 'object') parameters.degradationPreference = wanted;
      } catch (_) {}
      return setParams.call(this, parameters, ...rest);
    };
  }
  function applyDegradation(sender, params) {
    const wanted = degradationFor(sender.track);
    if (!wanted || params.degradationPreference === wanted || !params.encodings?.length) return;
    sender.setParameters({...params, degradationPreference: wanted}).catch(() => {});
  }
  if (peerProto && typeof peerProto.setRemoteDescription === 'function') {
    const setRemote = peerProto.setRemoteDescription;
    peerProto.setRemoteDescription = function(description, ...rest) {
      try {
        if (description?.type === 'answer' && typeof description.sdp === 'string' && sendsCapture(this))
          description = {type: description.type, sdp: raiseStartBitrate(description.sdp)};
      } catch (_) {}
      return setRemote.call(this, description, ...rest);
    };
  }
  const previous = new WeakMap();
  async function reportStats() {
    for (const current of sharing.values()) {
      let limitKbps = null, limitFps = null;
      const out = {request: current.request.slice(0, 8), received: current.received || 0,
        skipped: current.skipped || 0, senders: []};
      current.received = 0; current.skipped = 0;
      for (const ref of [...peers]) {
        const pc = ref.deref();
        if (!pc || pc.connectionState === 'closed') { peers.delete(ref); continue; }
        let senders = [];
        try { senders = pc.getSenders().filter(sender => sender.track === current.track); } catch (_) {}
        for (const sender of senders) {
          const report = await sender.getStats();
          const params = sender.getParameters?.() || {};
          applyDegradation(sender, params);
          for (const stat of report.values()) {
            if (stat.type !== 'outbound-rtp') continue;
            const before = previous.get(sender)?.[stat.ssrc];
            const kbps = before ? Math.round((stat.bytesSent - before.bytes) * 8 / (stat.timestamp - before.time)) : null;
            const memory = previous.get(sender) || {};
            memory[stat.ssrc] = {bytes: stat.bytesSent, time: stat.timestamp};
            previous.set(sender, memory);
            const codec = stat.codecId && report.get(stat.codecId);
            const source = stat.mediaSourceId && report.get(stat.mediaSourceId);
            const encoding = (params.encodings || []).find(e => !stat.rid || e.rid === stat.rid) || {};
            if (encoding.maxBitrate) limitKbps = Math.max(limitKbps || 0, encoding.maxBitrate / 1000);
            if (encoding.maxFramerate) limitFps = Math.max(limitFps || 0, encoding.maxFramerate);
            out.senders.push({
              rid: stat.rid || '', size: `${stat.frameWidth || 0}x${stat.frameHeight || 0}`,
              fps: stat.framesPerSecond || 0, kbps, targetKbps: stat.targetBitrate ? Math.round(stat.targetBitrate / 1000) : null,
              maxKbps: encoding.maxBitrate ? Math.round(encoding.maxBitrate / 1000) : null,
              maxFps: encoding.maxFramerate || null, scaleDown: encoding.scaleResolutionDownBy || null,
              limit: stat.qualityLimitationReason || '', limitChanges: stat.qualityLimitationResolutionChanges || 0,
              encoder: stat.encoderImplementation || '', hardware: stat.powerEfficientEncoder ?? null,
              codec: codec?.mimeType || '', degradation: params.degradationPreference || '',
              sourceSize: source ? `${source.width || 0}x${source.height || 0}` : '', sourceFps: source?.framesPerSecond || 0,
              hint: current.track.contentHint || ''
            });
          }
        }
      }
      adaptHeight(current, limitKbps, limitFps);
      out.height = current.height || null;
      notify('capture-stats', current.request, out);
    }
  }

  // Fit the resolution to the bitrate Discord grants, as its own app does: below
  // a certain number of bits per pixel the encoder drops frames instead. Lower at
  // once, raise only after two reports in a row. 'Texte' (15 i/s) keeps full size.
  // The frame rate Discord allows (it may cap a 60 i/s choice at 30) sets both the
  // bits per pixel and the capture pace: frames captured beyond it would be dropped
  // unevenly by the encoder, which looks jerky.
  const HEIGHTS = [1080, 720, 540, 480, 360];
  function adaptHeight(current, kbps, fps) {
    const chosen = current.fps || 30;
    const rate = Math.min(Math.round(fps) || chosen, chosen);
    if (rate >= 5 && rate !== (current.rate || chosen)) {
      current.rate = rate;
      host.postMessage({type:'capture-size', request:current.request, height:current.height || 1080, fps:rate});
    }
    if (!kbps || chosen <= 15) return;
    const bitsPerPixel = rate >= 60 ? 0.075 : 0.05;
    const pixels = kbps * 1000 / (rate * bitsPerPixel);
    const ideal = Math.sqrt(pixels * 9 / 16);
    const height = HEIGHTS.find(h => h <= ideal) || 360;
    const now = current.height || 1080;
    if (height < now) {
      current.height = height; current.raise = 0;
      host.postMessage({type:'capture-size', request:current.request, height, fps:current.rate || chosen});
    } else if (height > now && ++current.raise >= 2) {
      current.height = height; current.raise = 0;
      host.postMessage({type:'capture-size', request:current.request, height, fps:current.rate || chosen});
    } else if (height === now) {
      current.raise = 0;
    }
  }
  setInterval(() => { if (sharing.size) reportStats().catch(() => {}); }, 2000);
  const notify = (type, request, stats) => host.postMessage(stats ? {type, request, stats} : {type, request});
  const error = message => new DOMException(message, 'NotAllowedError');
  function stop(request, message, send) {
    if (pending?.request === request) {
      clearTimeout(pending.timeout);
      pending.reject(error(message || 'Partage annulé.'));
      pending = null;
    }
    const current = sharing.get(request);
    if (current) {
      sharing.delete(request);
      clearInterval(current.watchdog);
      try { current.originalStop(); } catch (_) {}
      if (current.writer) current.writer.abort().catch(() => {});
      if (current.audioTrack) {
        try { current.audioTrack.stop(); } catch (_) {}
        current.audioWriter.abort().catch(() => {});
      }
    }
    if (send) notify('capture-stop', request);
  }
  const getDisplayMedia = function(options) {
    // The native picker itself requires a deliberate source selection and confirmation.
    // Discord can request capture after asynchronous UI work, when transient activation is gone.
    if (window.__allcordsNativeCaptureEnabled === false)
      return original.call(this, options);
    if (pending)
      return Promise.reject(error('Un sélecteur de partage est déjà ouvert.'));
    const request = crypto.randomUUID();
    return new Promise((resolve, reject) => {
      const timeout = setTimeout(() => stop(request, 'Le sélecteur a expiré.', true), 120000);
      pending = {request, resolve, reject, timeout};
      notify('capture-request', request);
    });
  };
  // Cover both ordinary instance calls and calls through MediaDevices.prototype.
  const proto = Object.getPrototypeOf(devices);
  if (proto && proto.getDisplayMedia === original) proto.getDisplayMedia = getDisplayMedia;
  devices.getDisplayMedia = getDisplayMedia;
  host.addEventListener('message', event => {
    const data = event.data;
    if (data?.type === 'native-capture-end' && typeof data.request === 'string')
      stop(data.request, data.message, false);
  });
  // The PC's sound (Allcords and the call excluded), 20 ms per buffer, written to the
  // audio track that goes with the shared picture.
  function playAudio(event, data) {
    const buffer = event.getBuffer();
    let audio;
    try {
      const current = sharing.get(data.request);
      const {frames, channels, rate} = data;
      if (!current?.audioWriter || !Number.isInteger(frames) || frames < 1 || frames > 4800 ||
          (channels !== 1 && channels !== 2) || rate !== 48000 ||
          buffer.byteLength !== frames * channels * 4) return;
      const now = performance.now() * 1000;
      // Keep the sound on the same clock as the picture; re-anchor after a pause.
      if (!current.audioTime || Math.abs(current.audioTime - now) > 200000) current.audioTime = now;
      audio = new AudioData({format:'f32', sampleRate:rate, numberOfFrames:frames,
        numberOfChannels:channels, timestamp:Math.round(current.audioTime), data:new Float32Array(buffer)});
      current.audioTime += frames * 1e6 / rate;
      if ((current.audioWriter.desiredSize ?? 1) < -10) return;
      current.audioWriter.write(audio).catch(() => {});
      audio = null;
    } catch (_) {
    } finally {
      if (audio) audio.close();
      try { host.releaseBuffer(buffer); } catch (_) {}
    }
  }
  host.addEventListener('sharedbufferreceived', async event => {
    const data = event.additionalData;
    if (data?.type === 'native-capture-audio') return playAudio(event, data);
    if (data?.type !== 'native-capture-frame') return;
    const buffer = event.getBuffer();
    const request = data.request;
    let frame;
    let acknowledged = false;
    // Hand the buffer back as soon as its pixels are copied, so the next frame can
    // leave while Discord is still encoding this one.
    const acknowledge = () => {
      if (acknowledged) return;
      acknowledged = true;
      try { host.releaseBuffer(buffer); } catch (_) {}
      notify('capture-ack', request);
    };
    try {
      if (pending?.request !== request && !sharing.has(request)) return;
      const {width, height} = data;
      const nv12 = data.format === 'NV12';
      const expected = nv12 ? width * height * 3 / 2 : width * height * 4;
      if (!Number.isInteger(width) || !Number.isInteger(height) ||
          width < 2 || height < 2 || width > 1920 || height > 1080 ||
          (nv12 && (width % 2 || height % 2)) ||
          buffer.byteLength !== expected) throw new Error('Image de capture invalide.');
      if (!sharing.has(request)) {
        let track, writer, canvas, context;
        if (typeof MediaStreamTrackGenerator === 'function' && typeof VideoFrame === 'function') {
          try {
            track = new MediaStreamTrackGenerator({kind:'video'});
            writer = track.writable.getWriter();
          } catch (_) { track = null; }
        }
        if (!track) {
          canvas = document.createElement('canvas');
          canvas.width = width;
          canvas.height = height;
          context = canvas.getContext('2d', {alpha:false});
          if (!context) throw new Error('Capture vidéo indisponible.');
          track = canvas.captureStream(0).getVideoTracks()[0];
        }
        // What to give up when Discord's bitrate is short, from the chosen rate:
        // 60 i/s keeps motion fluid (lower resolution), 15 i/s keeps text sharp
        // (fewer frames), 30 i/s balances both.
        try { track.contentHint = data.fps >= 60 ? 'motion' : data.fps <= 15 ? 'detail' : ''; } catch (_) {}
        let audioTrack = null, audioWriter = null;
        if (data.audio && typeof MediaStreamTrackGenerator === 'function' && typeof AudioData === 'function') {
          try {
            audioTrack = new MediaStreamTrackGenerator({kind:'audio'});
            audioWriter = audioTrack.writable.getWriter();
          } catch (_) { audioTrack = audioWriter = null; }
        }
        const originalStop = track.stop.bind(track);
        const nativeSettings = track.getSettings.bind(track);
        const current = {request, track, writer, audioTrack, audioWriter, canvas, context, originalStop, width, height, surface:data.surface,
          fps:data.fps || 30, raise:0,
          degradation:data.fps >= 60 ? 'maintain-framerate' : data.fps <= 15 ? 'maintain-resolution' : 'balanced',
          watchdog:setInterval(() => {
            if (track.readyState === 'ended') stop(request, '', true);
          }, 1000)};
        track.stop = () => stop(request, '', true);
        track.getSettings = () => ({
          ...nativeSettings(), width:current.width, height:current.height,
          frameRate:data.fps || 30, displaySurface:current.surface, logicalSurface:true,
          cursor:'always'
        });
        sharing.set(request, current);
      }
      const current = sharing.get(request);
      current.received = (current.received || 0) + 1;
      current.width = width;
      current.height = height;
      if (current.writer) {
        frame = new VideoFrame(new Uint8Array(buffer), nv12 ? {
          format:'NV12', codedWidth:width, codedHeight:height,
          colorSpace:{primaries:'bt709', transfer:'bt709', matrix:'bt709', fullRange:false},
          timestamp:Math.round(performance.now()*1000)
        } : {
          format:'BGRA', codedWidth:width, codedHeight:height,
          timestamp:Math.round(performance.now()*1000)
        });
        acknowledge();
        // Drop the frame rather than queue it when the encoder is behind:
        // a queue only adds delay.
        if (current.busy && !pending) { current.skipped = (current.skipped || 0) + 1; return; }
        current.busy = true;
        try { await current.writer.write(frame); } finally { current.busy = false; }
      } else {
        const {canvas, context, track} = current;
        if (canvas.width !== width) canvas.width = width;
        if (canvas.height !== height) canvas.height = height;
        const source = new Uint8Array(buffer);
        const rgba = new Uint8ClampedArray(width * height * 4);
        if (nv12) {
          // Studio-range BT.709 to RGB, only for the rare canvas fallback.
          for (let y = 0; y < height; y++) {
            for (let x = 0; x < width; x++) {
              const luma = 1.164 * (source[y * width + x] - 16);
              const uv = width * height + (y >> 1) * width + (x & ~1);
              const u = source[uv] - 128, v = source[uv + 1] - 128;
              const i = (y * width + x) * 4;
              rgba[i] = luma + 1.793 * v;
              rgba[i + 1] = luma - 0.213 * u - 0.533 * v;
              rgba[i + 2] = luma + 2.112 * u;
              rgba[i + 3] = 255;
            }
          }
        } else {
          for (let i = 0; i < source.length; i += 4) {
            rgba[i] = source[i + 2]; rgba[i + 1] = source[i + 1];
            rgba[i + 2] = source[i]; rgba[i + 3] = 255;
          }
        }
        acknowledge();
        context.putImageData(new ImageData(rgba, width, height), 0, 0);
        track.requestFrame();
      }
      if (pending?.request === request && sharing.get(request) === current) {
        clearTimeout(pending.timeout);
        const resolve = pending.resolve;
        pending = null;
        resolve(new MediaStream(current.audioTrack ? [current.track, current.audioTrack] : [current.track]));
        notify('capture-ready', request);
      }
    } catch (err) {
      stop(request, 'La capture native n’a pas démarré. Utilise le partage standard si nécessaire.', true);
    } finally {
      if (frame) frame.close();
      acknowledge();
    }
  });
  window.addEventListener('pagehide', () => {
    if (pending) stop(pending.request, '', true);
    for (const request of [...sharing.keys()]) stop(request, '', true);
  });
})();
