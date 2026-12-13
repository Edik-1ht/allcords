const {test} = require('node:test');
const assert = require('node:assert/strict');
const vm = require('node:vm');
const fs = require('node:fs');
const path = require('node:path');
const script = fs.readFileSync(path.join(__dirname, '../src/native_capture.js'), 'utf8');

function fixture(enabled = true, origin = 'https://discord.com') {
  const messages = [], handlers = {}, pixels = [];
  let standard = 0, requestedFrames = 0, sequence = 0;
  const tracks = [];
  const makeTrack = () => {const track = {readyState:'live', stop(){this.readyState='ended';}, getSettings(){return {};}, requestFrame(){requestedFrames++;}}; tracks.push(track); return track;};
  const standardStream = {};
  class Devices { getDisplayMedia(){standard++; return Promise.resolve(standardStream);} }
  const devices = new Devices();
  const host = {postMessage(message){messages.push(message);}, addEventListener(type, fn){handlers[type]=fn;}, releaseBuffer(){}};
  const win = {chrome:{webview:host}, __allcordsNativeCaptureEnabled:enabled, addEventListener(){}};
  win.top = win;
  const context = vm.createContext({window:win, location:{origin}, navigator:{mediaDevices:devices, userActivation:{isActive:false}},
    crypto:{randomUUID:()=> `11111111-1111-4111-8111-${String(++sequence).padStart(12,'0')}`}, DOMException,
    setTimeout, clearTimeout, setInterval, clearInterval,
    document:{createElement(){return {getContext(){return {putImageData(image){pixels.push(Array.from(image.data));}};}, captureStream(){const track = makeTrack();return {getVideoTracks(){return [track];}};}};}},
    ImageData:class {constructor(data){this.data=data;}}, MediaStream:class {constructor(tracks){this.tracks=tracks;}}});
  vm.runInContext(script, context);
  return {devices, messages, handlers, pixels, win, get track(){return tracks[0];}, standardStream, standard:()=>standard, frames:()=>requestedFrames};
}

test('native picker is requested even after transient activation and without track generator', async () => {
  const f = fixture();
  const promise = f.devices.getDisplayMedia({video:true});
  assert.equal(f.standard(), 0);
  assert.equal(f.messages[0].type, 'capture-request');
  const request = f.messages[0].request;
  const buffer = new Uint8Array([1,2,3,0,1,2,3,0,1,2,3,0,1,2,3,0]).buffer;
  await f.handlers.sharedbufferreceived({additionalData:{type:'native-capture-frame',request,width:2,height:2,fps:30,surface:'window'},getBuffer:()=>buffer});
  const stream = await promise;
  assert.equal(stream.tracks[0], f.track);
  assert.deepEqual(f.pixels[0].slice(0,4), [3,2,1,255]);
  assert.equal(f.frames(), 1);
  assert.equal(f.track.getSettings().frameRate, 30);
  f.track.stop();
  assert.equal(f.messages.at(-1).type, 'capture-stop');
});

test('prototype call uses native picker and cancellation rejects without browser dialog', async () => {
  const f = fixture();
  const promise = Object.getPrototypeOf(f.devices).getDisplayMedia.call(f.devices);
  assert.equal(f.messages[0].type, 'capture-request');
  f.handlers.message({data:{type:'native-capture-end',request:f.messages[0].request,message:'Annulé'}});
  await assert.rejects(promise, {name:'NotAllowedError'});
  assert.equal(f.standard(),0);
});

test('standard picker is only called after explicit opt-out', async () => {
  const f = fixture(false);
  assert.equal(await f.devices.getDisplayMedia(),f.standardStream);
  assert.equal(f.standard(),1);
  assert.equal(f.messages.length,0);
});

test('other origins are not hooked', async () => {
  const f = fixture(true, 'https://example.com');
  assert.equal(await f.devices.getDisplayMedia(), f.standardStream);
  assert.equal(f.messages.length,0);
});

async function sendFrame(f, request, surface='window') {
  const buffer = new Uint8Array(16).buffer;
  await f.handlers.sharedbufferreceived({additionalData:{type:'native-capture-frame',request,width:2,height:2,fps:30,surface},getBuffer:()=>buffer});
}

test('change stream requests a new native source and cancellation keeps the old track', async () => {
  const f = fixture();
  const first = f.devices.getDisplayMedia();
  const oldKey = f.messages[0].request;
  await sendFrame(f, oldKey);
  const old = (await first).tracks[0];
  const second = f.devices.getDisplayMedia();
  const newKey = f.messages.at(-1).request;
  assert.notEqual(oldKey, newKey);
  f.handlers.message({data:{type:'native-capture-end',request:newKey,message:'Annulé'}});
  await assert.rejects(second, {name:'NotAllowedError'});
  assert.equal(old.readyState, 'live');
  await sendFrame(f, oldKey);
  assert.equal(f.frames(), 2);
  old.stop();
});

test('replacement returns a distinct track and stopping the old one does not stop the new one', async () => {
  const f = fixture();
  const first = f.devices.getDisplayMedia();
  const oldKey = f.messages[0].request;
  await sendFrame(f, oldKey);
  const old = (await first).tracks[0];
  const second = f.devices.getDisplayMedia();
  const newKey = f.messages.at(-1).request;
  await sendFrame(f, newKey, 'monitor');
  const replacement = (await second).tracks[0];
  assert.notEqual(old, replacement);
  assert.equal(old.readyState, 'live');
  assert.equal(replacement.getSettings().displaySurface, 'monitor');
  assert.ok(f.messages.some(m=>m.type==='capture-ready' && m.request===newKey));
  old.stop();
  assert.equal(replacement.readyState, 'live');
  await sendFrame(f, newKey);
  replacement.stop();
});

test('failed replacement does not interrupt original stream', async () => {
  const f = fixture();
  const first = f.devices.getDisplayMedia();
  const oldKey = f.messages[0].request;
  await sendFrame(f, oldKey);
  const old = (await first).tracks[0];
  const second = f.devices.getDisplayMedia();
  const newKey = f.messages.at(-1).request;
  const buffer = new Uint8Array(1).buffer;
  await f.handlers.sharedbufferreceived({additionalData:{type:'native-capture-frame',request:newKey,width:2,height:2},getBuffer:()=>buffer});
  await assert.rejects(second, {name:'NotAllowedError'});
  assert.equal(old.readyState, 'live');
  assert.ok(!f.messages.some(m=>m.type==='capture-ready' && m.request===newKey));
  await sendFrame(f, oldKey);
  old.stop();
});
