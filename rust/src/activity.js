(() => {
  if (location.origin !== 'https://discord.com' || window !== window.top) return;

  const connections = new Set();
  const captures = new Set();
  const peer = window.RTCPeerConnection?.prototype;
  for (const method of ['setLocalDescription', 'setRemoteDescription']) {
    const original = peer?.[method];
    if (typeof original !== 'function') continue;
    peer[method] = function (...args) {
      connections.add(this);
      return original.apply(this, args);
    };
  }

  // Camera start-up outcome, so Allcords can say why a preview stays grey.
  const host = window.chrome?.webview;
  const report = message => {
    try { host?.postMessage({type: 'camera', ...message}); } catch { /* Not in Allcords. */ }
  };
  function reportCamera(stream) {
    const track = stream.getVideoTracks()[0];
    if (!track) return;
    const label = String(track.label || '').slice(0, 120);
    // A source that opens but never delivers an image leaves the track muted.
    setTimeout(() => {
      if (track.readyState === 'live') report({ok: !track.muted, label, error: track.muted ? 'NoFrames' : ''});
    }, 4000);
  }

  // Discord names the camera picked in its list only as a preference, so the browser may
  // open another one (the default webcam instead of OBS Virtual Camera). Ask for exactly
  // the chosen camera; if it cannot start, the error says why instead of a wrong picture.
  function exactCamera(constraints) {
    const video = constraints.video;
    if (!video || video === true) return constraints;
    const id = typeof video.deviceId === 'string' ? video.deviceId
      : typeof video.deviceId?.ideal === 'string' ? video.deviceId.ideal : null;
    if (!id || id === 'default') return constraints;
    return {...constraints, video: {...video, deviceId: {exact: id}}};
  }

  // Camera: when Discord's bitrate is short, lower the resolution a little rather
  // than drop frames, so the picture stays fluid ("balanced"). With "Caméra nette"
  // on, keep the resolution and send fewer frames instead. Discord's bitrate and
  // resolution limits are untouched either way.
  const cameras = new WeakSet();
  const cameraPreference = () => (window.__allcordsSharpCamera ? 'maintain-resolution' : 'balanced');
  const senderProto = window.RTCRtpSender?.prototype;
  const setParams = senderProto?.setParameters;
  if (typeof setParams === 'function') {
    senderProto.setParameters = function (parameters, ...rest) {
      try {
        if (this.track && cameras.has(this.track) && parameters && typeof parameters === 'object') {
          parameters.degradationPreference = cameraPreference();
        }
      } catch { /* Keep Discord's parameters. */ }
      return setParams.call(this, parameters, ...rest);
    };
  }

  // Video watched from others: a slightly deeper buffer (150 ms) lets late and
  // resent packets arrive in time instead of freezing the picture.
  const VIDEO_BUFFER_MS = 150;
  const tuned = new WeakSet();
  const cameraApplied = new WeakMap();
  function tune(connection) {
    let senders = [], receivers = [];
    try { senders = connection.getSenders(); receivers = connection.getReceivers(); } catch { return; }
    for (const sender of senders) {
      const wanted = cameraPreference();
      if (!sender.track || !cameras.has(sender.track) || cameraApplied.get(sender) === wanted) continue;
      try {
        const params = sender.getParameters();
        if (!params.encodings?.length) continue;
        cameraApplied.set(sender, wanted);
        if (params.degradationPreference !== wanted) {
          sender.setParameters({...params, degradationPreference: wanted}).catch(() => cameraApplied.delete(sender));
        }
      } catch { /* Not supported here. */ }
    }
    for (const receiver of receivers) {
      if (receiver.track?.kind !== 'video' || tuned.has(receiver) || !('jitterBufferTarget' in receiver)) continue;
      tuned.add(receiver);
      try {
        if (!(receiver.jitterBufferTarget >= VIDEO_BUFFER_MS)) receiver.jitterBufferTarget = VIDEO_BUFFER_MS;
      } catch { /* Not supported here. */ }
    }
  }
  setInterval(() => {
    for (const connection of connections) {
      if (connection.connectionState !== 'closed') tune(connection);
    }
  }, 1000);

  const devices = navigator.mediaDevices;
  for (const method of ['getUserMedia', 'getDisplayMedia']) {
    const original = devices?.[method];
    if (typeof original !== 'function') continue;
    devices[method] = function (...args) {
      const camera = method === 'getUserMedia' && !!args[0]?.video;
      if (camera) args = [exactCamera(args[0]), ...args.slice(1)];
      return original.apply(this, args).then(stream => {
        for (const track of stream.getTracks()) captures.add(track);
        if (camera) {
          for (const track of stream.getVideoTracks()) cameras.add(track);
          reportCamera(stream);
        }
        return stream;
      }, error => {
        if (camera) report({ok: false, error: String(error?.name || 'Error'), detail: String(error?.message || '')});
        throw error;
      });
    };
  }

  // Keep the entire view while audio, camera, or screen sharing may still be in use.
  Object.defineProperty(window, '__allcordsCanUnload', {
    value() {
      for (const connection of connections) {
        if (connection.connectionState === 'closed' || connection.connectionState === 'failed') {
          connections.delete(connection);
        }
      }
      for (const track of captures) {
        if (track.readyState === 'ended') captures.delete(track);
      }
      return connections.size === 0 && captures.size === 0;
    },
  });

  // Diagnostics for streams and cameras watched from others: codec, decoder and how many
  // frames arrive versus how many are shown, kept in Allcords' local stream.log.
  const received = new WeakMap();
  async function reportReceived() {
    const streams = [];
    for (const connection of connections) {
      if (connection.connectionState === 'closed') continue;
      let report;
      try { report = await connection.getStats(); } catch { continue; }
      for (const stat of report.values()) {
        if (stat.type !== 'inbound-rtp' || stat.kind !== 'video') continue;
        const memory = received.get(connection) || {};
        const before = memory[stat.ssrc] || {received: 0, decoded: 0};
        memory[stat.ssrc] = {received: stat.framesReceived || 0, decoded: stat.framesDecoded || 0};
        received.set(connection, memory);
        const newReceived = (stat.framesReceived || 0) - before.received;
        const newDecoded = (stat.framesDecoded || 0) - before.decoded;
        if (!newReceived && !newDecoded && before.received) continue;
        const codec = stat.codecId && report.get(stat.codecId);
        streams.push({
          codec: codec?.mimeType || '', fmtp: String(codec?.sdpFmtpLine || '').slice(0, 120),
          decoder: stat.decoderImplementation || '', hardware: stat.powerEfficientDecoder ?? null,
          size: `${stat.frameWidth || 0}x${stat.frameHeight || 0}`, fps: stat.framesPerSecond || 0,
          received: newReceived, decoded: newDecoded, dropped: stat.framesDropped || 0,
          keyFrames: stat.keyFramesDecoded || 0, pli: stat.pliCount || 0, nack: stat.nackCount || 0,
          lost: stat.packetsLost || 0, bytes: stat.bytesReceived || 0, freezes: stat.freezeCount || 0,
          bufferMs: stat.jitterBufferEmittedCount ? Math.round(stat.jitterBufferDelay / stat.jitterBufferEmittedCount * 1000) : null,
        });
      }
    }
    if (!streams.length) return;
    try { host?.postMessage({type: 'receive-stats', streams: streams.slice(0, 8)}); } catch { /* Not in Allcords. */ }
  }
  setInterval(() => { if (connections.size) reportReceived().catch(() => {}); }, 5000);

})();
