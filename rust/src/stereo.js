(() => {
  if (location.origin !== 'https://discord.com' || window !== window.top) return;

  const devices = navigator.mediaDevices;
  const peer = window.RTCPeerConnection?.prototype;
  if (!devices || !peer || !devices.getSupportedConstraints().channelCount) return;

  const initial = window.__allcordsStereoConfig;
  let enabled = initial?.enabled === true;
  let revision = initial?.revision ?? 0;
  if (!initial) {
    try { enabled = localStorage.getItem('allcords.audio.stereo') === '1'; }
    catch { /* Older profiles can be migrated when web storage is available. */ }
  }

  const originalGetUserMedia = devices.getUserMedia;
  const microphoneTracks = new Map();
  const originalApplyConstraints = MediaStreamTrack.prototype.applyConstraints;

  // Two channels share one Opus stream: give them twice Discord's mono bitrate so each
  // side keeps the quality of a mono call (128 kb/s minimum, Opus' own cap 510 kb/s).
  const STEREO_MIN_BITRATE = 128000;
  const OPUS_MAX_BITRATE = 510000;
  const stereoBitrate = requested => Number.isFinite(requested) && requested > 0
    ? Math.min(Math.max(requested * 2, STEREO_MIN_BITRATE), OPUS_MAX_BITRATE)
    : STEREO_MIN_BITRATE;

  function stereoConstraints(audio) {
    return {
      ...(audio === true ? {} : audio),
      channelCount: { exact: 2 },
      echoCancellation: false,
      noiseSuppression: false,
      autoGainControl: false,
    };
  }

  function inputChannels() {
    let channels = null;
    for (const track of microphoneTracks.keys()) {
      if (track.readyState === 'ended') {
        microphoneTracks.delete(track);
        continue;
      }
      const count = track.getSettings().channelCount;
      if (Number.isInteger(count) && count > 0) channels = count;
    }
    return channels;
  }

  // Stereo capture is best-effort: if asking for stereo fails for ANY reason (a mono
  // microphone, but also a device the system can only open in mono, or one briefly busy
  // under load), fall back to the microphone Discord asked for. Being able to speak
  // always wins over the stereo upgrade, so unmuting is never blocked. A real permission
  // denial still rejects, because the plain request below rejects the same way.
  devices.getUserMedia = function (constraints) {
    if (!constraints?.audio) {
      return originalGetUserMedia.call(this, constraints);
    }

    const request = enabled
      ? originalGetUserMedia.call(this, {
        ...constraints,
        audio: stereoConstraints(constraints.audio),
      }).catch(() => originalGetUserMedia.call(this, constraints))
      : originalGetUserMedia.call(this, constraints);
    return request.then(stream => {
      inputChannels();
      for (const track of stream.getAudioTracks()) {
        microphoneTracks.set(track, constraints.audio === true ? {} : constraints.audio);
      }
      return stream;
    });
  };

  function applyMicrophoneConstraints(track, constraints) {
    if (!enabled) return originalApplyConstraints.call(track, constraints);
    return originalApplyConstraints.call(track, stereoConstraints(constraints))
      .catch(() => originalApplyConstraints.call(track, constraints));
  }

  MediaStreamTrack.prototype.applyConstraints = function (constraints) {
    if (!microphoneTracks.has(this)) return originalApplyConstraints.call(this, constraints);
    microphoneTracks.set(this, constraints);
    return applyMicrophoneConstraints(this, constraints);
  };

  // Sending stereo is the profile's choice. Discord may attach the microphone only after
  // negotiating, so an audio sender without a track yet counts as stereo too.
  const hasStereoSender = connection => enabled && connection.getTransceivers().some(transceiver =>
    transceiver.receiver.track?.kind === 'audio'
    && ['sendrecv', 'sendonly'].includes(transceiver.direction)
    && transceiver.sender.track?.readyState !== 'ended'
  );

  function stereoDescription(description, stereoSender, remoteAnswer = false) {
    if (!description?.sdp) return description;

    // RFC 7587: always ask to receive stereo (a listener that does not ask for it hears a
    // mono downmix, whatever the speaker sends), and signal stereo capture when enabled.
    const sdp = description.sdp.split(/(?=^m=)/m).map(section => {
      if (!section.startsWith('m=audio ')) return section;
      const newline = section.includes('\r\n') ? '\r\n' : '\n';
      const lines = section.split(/\r?\n/);
      const opus = lines.flatMap(line => {
        const match = /^a=rtpmap:(\d+) opus\/48000\/2\s*$/i.exec(line);
        return match ? [{ line, payload: match[1] }] : [];
      });

      for (const { line, payload } of opus) {
        const format = 'a=fmtp:' + payload;
        const index = lines.findIndex(entry => entry === format || entry.startsWith(format + ' '));
        const previous = index < 0 ? [] : lines[index].slice(format.length).split(';').map(value => value.trim());
        // A remote answer that explicitly asks for mono must stay mono.
        if (remoteAnswer && previous.some(value => /^stereo\s*=\s*0$/i.test(value))) continue;
        const requested = previous
          .map(value => /^maxaveragebitrate\s*=\s*(\d+)$/i.exec(value))
          .find(Boolean);
        const parameters = previous.filter(value => {
          const name = value.split('=')[0].trim().toLowerCase();
          return value && name !== 'stereo' && name !== 'maxaveragebitrate'
            && (!stereoSender || name !== 'sprop-stereo');
        });
        parameters.push('stereo=1');
        if (stereoSender) parameters.push('sprop-stereo=1');
        // Chromium's Opus encoder takes its target bitrate from the remote description.
        if (remoteAnswer) {
          parameters.push('maxaveragebitrate=' + stereoBitrate(requested && Number(requested[1]) / 2));
        } else if (requested) {
          parameters.push(requested[0]);
        }

        const fmtp = format + ' ' + parameters.join(';');
        if (index < 0) lines.splice(lines.indexOf(line) + 1, 0, fmtp);
        else lines[index] = fmtp;
      }

      return lines.join(newline);
    }).join('');

    return sdp === description.sdp ? description : { type: description.type, sdp };
  }

  for (const operation of ['createOffer', 'createAnswer']) {
    const original = peer[operation];
    peer[operation] = function (...args) {
      const result = original.apply(this, args);
      if (args.length > 1 || typeof args[0] === 'function') return result;

      return result.then(description => stereoDescription(description, hasStereoSender(this)));
    };
  }

  const originalSetLocal = peer.setLocalDescription;
  peer.setLocalDescription = function (description, ...callbacks) {
    if (callbacks.length || description?.type === 'rollback' || (description && !description.sdp)) {
      return originalSetLocal.apply(this, arguments);
    }
    if (description) {
      return originalSetLocal.call(this, stereoDescription(description, hasStereoSender(this)));
    }

    // Explicitly build the same offer or answer the optional-argument API would create.
    const offer = ['stable', 'have-local-offer', 'have-remote-pranswer'].includes(this.signalingState);
    return (offer ? this.createOffer() : this.createAnswer())
      .then(local => originalSetLocal.call(this, local));
  };

  const originalSetRemote = peer.setRemoteDescription;
  peer.setRemoteDescription = function (description, ...callbacks) {
    if (!enabled || callbacks.length || description?.type !== 'answer' || !hasStereoSender(this)) {
      return originalSetRemote.apply(this, arguments);
    }
    return originalSetRemote.call(this, stereoDescription(description, false, true));
  };

  // Discord sets its channel bitrate on the audio sender; widen it for stereo.
  const senderPrototype = window.RTCRtpSender?.prototype;
  const originalSetParameters = senderPrototype?.setParameters;
  const requestedBitrates = new WeakMap();
  function stereoParameters(sender, parameters) {
    if (!enabled || sender.track?.kind !== 'audio' || !parameters?.encodings) return parameters;
    return {
      ...parameters,
      encodings: parameters.encodings.map(encoding => {
        const requested = encoding.maxBitrate;
        if (!Number.isFinite(requested)) return encoding;
        requestedBitrates.set(sender, requested);
        return { ...encoding, maxBitrate: stereoBitrate(requested) };
      }),
    };
  }
  if (originalSetParameters) {
    senderPrototype.setParameters = function (parameters, ...rest) {
      return originalSetParameters.call(this, stereoParameters(this, parameters), ...rest);
    };
    const originalGetParameters = senderPrototype.getParameters;
    // Report Discord's own value back, so it does not keep re-applying it.
    senderPrototype.getParameters = function (...args) {
      const parameters = originalGetParameters.apply(this, args);
      const requested = requestedBitrates.get(this);
      if (enabled && requested !== undefined && parameters?.encodings) {
        for (const encoding of parameters.encodings) {
          if (encoding.maxBitrate === stereoBitrate(requested)) encoding.maxBitrate = requested;
        }
      }
      return parameters;
    };
  }

  Object.defineProperty(window, '__allcordsStereo', {
    value: Object.freeze({
      get enabled() { return enabled; },
      inputChannels,
      setEnabled(value, nextRevision) {
        if (nextRevision >= revision) {
          revision = nextRevision;
          if (enabled !== (value === true)) {
            enabled = value === true;
            inputChannels();
            for (const [track, constraints] of microphoneTracks) {
              applyMicrophoneConstraints(track, constraints).catch(() => {});
            }
          }
        }
        return enabled;
      },
    }),
  });
})();
