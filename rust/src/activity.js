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

  const devices = navigator.mediaDevices;
  for (const method of ['getUserMedia', 'getDisplayMedia']) {
    const original = devices?.[method];
    if (typeof original !== 'function') continue;
    devices[method] = function (...args) {
      const camera = method === 'getUserMedia' && !!args[0]?.video;
      if (camera) args = [exactCamera(args[0]), ...args.slice(1)];
      return original.apply(this, args).then(stream => {
        for (const track of stream.getTracks()) captures.add(track);
        if (camera) reportCamera(stream);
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
})();
