// Browser services for the emu web front end: keyboard, sound, storage, files
// and gamepads. wasm-bindgen copies this module next to the generated code.

let canvas = null;
let capture = true;
const keys = [];
let unsaved = false;

export function setup(canvasId) {
    canvas = document.getElementById(canvasId);
    const onKey = (down) => (e) => {
        const wake = () => { if (ac && ac.state === 'suspended') ac.resume(); };
        wake();
        if (e.isComposing || e.keyCode === 229) return;
        const target = e.target;
        if (target && target !== canvas && target !== document.body && target.tagName !== 'HTML') return;
        keys.push(e.code, e.key, down, e.repeat, e.ctrlKey);
        // a menu panel has the keyboard (the page keeps the keys from the machine
        // then, but still sees the shortcuts): the browser's handling is egui's
        if (!capture) return;
        // keep the browser's own uses of these keys out of the way while the
        // machine has the keyboard (reload, developer tools and full screen stay)
        const browserKey = e.code === 'F5' && (e.ctrlKey || e.metaKey)
            || e.code === 'F11' || e.code === 'F12'
            || ((e.ctrlKey || e.metaKey) && ['KeyR', 'KeyW', 'KeyT', 'KeyN', 'KeyQ'].includes(e.code));
        if (!browserKey) e.preventDefault();
    };
    window.addEventListener('keydown', onKey(true), true);
    window.addEventListener('keyup', onKey(false), true);
    // the menu key (and a long press) would open the browser's menu over the machine
    window.addEventListener('contextmenu', (e) => e.preventDefault());
    // keys held while the page loses focus would stay pressed
    window.addEventListener('blur', () => keys.push('__blur', '', false, false, false));
    for (const ev of ['pointerdown', 'touchstart']) {
        window.addEventListener(ev, () => { if (ac && ac.state === 'suspended') ac.resume(); }, true);
    }
    window.addEventListener('beforeunload', (e) => {
        if (unsaved) { e.preventDefault(); e.returnValue = ''; }
    });
    // the machine's mouse: while the canvas holds the pointer lock, the motion and
    // the buttons are the machine's, and egui sees none of them
    const onMouse = (e) => {
        if (document.pointerLockElement !== canvas) return;
        // pointer events (a stopped pointerdown also drops the mouse events)
        // for the buttons; the motion too, but not every browser puts it in them: then
        // it is in the mousemove that follows
        if (e.type === 'pointermove' || (e.type === 'mousemove' && !pointerMoved)) {
            mouseDx += e.movementX || 0;
            mouseDy += e.movementY || 0;
        }
        if (e.type === 'pointermove') pointerMoved = !!(e.movementX || e.movementY);
        if (e.type.startsWith('pointer')) mouseButtons = e.buttons & 7;
        e.stopPropagation();
        e.preventDefault();
    };
    for (const ev of ['mousemove', 'mousedown', 'mouseup', 'pointermove', 'pointerdown', 'pointerup', 'wheel', 'click']) {
        window.addEventListener(ev, onMouse, { capture: true, passive: false });
    }
    document.addEventListener('pointerlockchange', () => {
        if (document.pointerLockElement !== canvas) mouseButtons = 0;
    });
    watchUpdates();
}

let mouseDx = 0;
let mouseDy = 0;
let mouseButtons = 0;
let pointerMoved = false;

/** Ask for the pointer lock on the canvas (after a click: the browser wants one). */
export function mouseLock() {
    if (canvas && canvas.requestPointerLock && document.pointerLockElement !== canvas) {
        const r = canvas.requestPointerLock();
        if (r && r.catch) r.catch(() => { });
    }
}

export function mouseUnlock() {
    if (document.pointerLockElement === canvas) document.exitPointerLock();
}

export function mouseLocked() { return !!canvas && document.pointerLockElement === canvas; }

/** The motion since the last call and the buttons (bit 0 left, 1 right, 2 middle). */
export function takeMouse() {
    const r = [mouseDx, mouseDy, mouseButtons];
    mouseDx = 0;
    mouseDy = 0;
    return r;
}

/** Key events since the last call: code, key, down, repeat, ctrl (flat). */
export function takeKeys() {
    return keys.splice(0, keys.length);
}

export function setCapture(on) { capture = on; }

/** A phone or tablet: the main pointer is a finger. */
export function touchFirst() {
    try { return matchMedia('(pointer: coarse)').matches; } catch (e) { return false; }
}

/** Whether a hardware keyboard is attached, where the host can tell (the
 * Android app asks the system): 1 yes, 0 no, -1 cannot tell (a browser). */
export function hardwareKeyboard() {
    try {
        if (window.EmuAndroid && window.EmuAndroid.hasKeyboard) return window.EmuAndroid.hasKeyboard() ? 1 : 0;
    } catch (e) { }
    return -1;
}
export function setUnsaved(on) { unsaved = on; }
export function language() { return navigator.language || ''; }
export function dataBase() { return (window.EMU_CONFIG && window.EMU_CONFIG.data) || 'data/'; }

// ------------------------------------------------------------------ sound

let ac = null;
let next = 0;
/** everything queued goes through this, so muting silences it at once */
let master = null;
let muted = false;

export function audioRate() {
    if (!ac) {
        try { ac = new AudioContext({ latencyHint: 'interactive' }); } catch (e) { return 0; }
        master = ac.createGain();
        master.gain.value = muted ? 0 : 1;
        master.connect(ac.destination);
    }
    return ac.sampleRate;
}

/** Sound off or on, including what is already queued. */
export function setMuted(on) {
    muted = on;
    if (master) master.gain.value = on ? 0 : 1;
}

/** Queue interleaved stereo samples right after what is already queued. */
export function audioPush(buf) {
    if (!ac || ac.state !== 'running') return;
    const n = buf.length >> 1;
    if (n === 0) return;
    const now = ac.currentTime;
    if (next < now + 0.01) next = now + 0.06; // ran dry: start again with some headroom
    if (next > now + 0.3) return; // too far ahead: drop
    const b = ac.createBuffer(2, n, ac.sampleRate);
    const l = b.getChannelData(0), r = b.getChannelData(1);
    for (let i = 0; i < n; i++) { l[i] = buf[2 * i]; r[i] = buf[2 * i + 1]; }
    const s = ac.createBufferSource();
    s.buffer = b;
    s.connect(master);
    s.start(next);
    next += n / ac.sampleRate;
}

export function audioRunning() { return !!ac && ac.state === 'running'; }

// ------------------------------------------------------------------ storage (IndexedDB)

let dbp = null;
function db() {
    if (!dbp) {
        dbp = new Promise((ok, fail) => {
            const r = indexedDB.open('emu', 1);
            r.onupgradeneeded = () => r.result.createObjectStore('files');
            r.onsuccess = () => ok(r.result);
            r.onerror = () => fail(r.error);
        });
    }
    return dbp;
}
function tx(mode, f) {
    return db().then((d) => new Promise((ok, fail) => {
        const t = d.transaction('files', mode);
        const req = f(t.objectStore('files'));
        t.oncomplete = () => ok(req ? req.result : undefined);
        t.onerror = () => fail(t.error);
    }));
}
export function dbPut(key, data) { return tx('readwrite', (s) => s.put(data, key)); }
export function dbGet(key) { return tx('readonly', (s) => s.get(key)).then((v) => v === undefined ? null : new Uint8Array(v)); }
export function dbDelete(key) { return tx('readwrite', (s) => s.delete(key)); }
export function dbKeys(prefix) {
    return tx('readonly', (s) => s.getAllKeys()).then((ks) => ks.filter((k) => typeof k === 'string' && k.startsWith(prefix)));
}

export function prefGet(key) { try { return localStorage.getItem('emu.' + key); } catch (e) { return null; } }
export function prefSet(key, v) { try { localStorage.setItem('emu.' + key, v); } catch (e) { } }

// ------------------------------------------------------------------ files

/** Let the user pick files; resolves to [name, bytes, name, bytes, ...]. */
export function pickFiles(accept, multiple) {
    return new Promise((ok) => {
        const input = document.createElement('input');
        input.type = 'file';
        if (accept) input.accept = accept;
        input.multiple = multiple;
        input.style.display = 'none';
        document.body.appendChild(input);
        let done = false;
        const finish = (v) => { if (!done) { done = true; input.remove(); ok(v); } };
        input.addEventListener('change', async () => {
            const out = [];
            for (const f of input.files) out.push(f.name, new Uint8Array(await f.arrayBuffer()));
            finish(out);
        });
        input.addEventListener('cancel', () => finish([]));
        input.click();
    });
}

export function download(name, data) {
    if (window.EmuAndroid) {
        // the Android app (packaging/android): its "save as" dialog
        let bin = '';
        for (let i = 0; i < data.length; i += 0x8000) bin += String.fromCharCode.apply(null, data.subarray(i, i + 0x8000));
        window.EmuAndroid.save(name, btoa(bin));
        return;
    }
    const url = URL.createObjectURL(new Blob([data], { type: 'application/octet-stream' }));
    const a = document.createElement('a');
    a.href = url;
    a.download = name;
    document.body.appendChild(a);
    a.click();
    a.remove();
    setTimeout(() => URL.revokeObjectURL(url), 10000);
}

/** Text of a server page (a list, a folder listing), or null. */
export async function fetchText(url) {
    try {
        const r = await fetch(url, { cache: 'no-cache' });
        if (!r.ok) return null;
        return await r.text();
    } catch (e) {
        return null;
    }
}

/** Bytes of a file on the server, or null (missing, or an HTML fallback page). */
export async function fetchBytes(url) {
    try {
        const r = await fetch(url, { cache: 'no-cache' });
        if (!r.ok) return null;
        const type = r.headers.get('content-type') || '';
        if (type.startsWith('text/html')) return null;
        return new Uint8Array(await r.arrayBuffer());
    } catch (e) {
        return null;
    }
}

export function isFullscreen() { return !!document.fullscreenElement; }

/** Full screen on or off (nothing when it already is, or is not allowed here). */
export function setFullscreen(on) {
    if (on !== !!document.fullscreenElement) toggleFullscreen();
}

export function toggleFullscreen() {
    if (document.fullscreenElement) {
        document.exitFullscreen();
    } else if (!document.fullscreenEnabled || !document.documentElement.requestFullscreen) {
        console.warn('emu: full screen is not allowed here (embedded page or browser setting)');
    } else {
        document.documentElement.requestFullscreen().catch((e) => console.warn('emu: full screen refused:', e && e.message));
    }
}

/** A short tick under the finger (an on-screen key was touched): the Android
 * app's own haptic feedback, which follows the system's touch-vibration
 * setting, or the Vibration API where the browser has one (Android browsers;
 * not iOS or desktops). */
export function haptic() {
    try {
        if (window.EmuAndroid && window.EmuAndroid.haptic) {
            window.EmuAndroid.haptic();
        } else if (navigator.vibrate) {
            navigator.vibrate(10);
        }
    } catch (e) { }
}

// ------------------------------------------------------------------ updates

// The service worker (sw.js, made by packaging/web/build.sh) keeps the page's
// files for use offline and as an installed app. A new build on the server
// installs beside the running one and waits; the page offers to switch.

let swReg = null;
let waitingVersion = '';
let switching = false;

function watchUpdates() {
    // not in the Android app (its page comes with the APK) or on plain http
    if (window.EmuAndroid || !window.isSecureContext || !('serviceWorker' in navigator)) return;
    const found = (w) => {
        const ch = new MessageChannel();
        ch.port1.onmessage = (e) => { waitingVersion = String(e.data || '?'); };
        w.postMessage('version', [ch.port2]);
    };
    navigator.serviceWorker.register('sw.js', { updateViaCache: 'none' }).then((r) => {
        swReg = r;
        // only an update when a version already runs the page (not the first visit)
        if (r.waiting && navigator.serviceWorker.controller) found(r.waiting);
        r.addEventListener('updatefound', () => {
            const w = r.installing;
            if (!w) return;
            w.addEventListener('statechange', () => {
                if (w.state === 'installed' && navigator.serviceWorker.controller) found(w);
            });
        });
        const check = () => r.update().catch(() => { });
        setInterval(check, 60 * 60 * 1000);
        document.addEventListener('visibilitychange', () => { if (document.visibilityState === 'visible') check(); });
    }).catch((e) => console.warn('emu: no service worker:', e && e.message));
    navigator.serviceWorker.addEventListener('controllerchange', () => {
        if (switching) location.reload();
    });
}

/** The version waiting to take over the page, or "". */
export function updateReady() { return waitingVersion; }

/** Switch to the waiting version: it takes over, then the page reloads. */
export function applyUpdate() {
    if (swReg && swReg.waiting) {
        switching = true;
        swReg.waiting.postMessage('activate');
    }
}

// ------------------------------------------------------------------ gamepads

// PAD_* bits of emu-core: up, down, left, right, then A B X Y L R Select Start
const STD = [[12, 0], [13, 1], [14, 2], [15, 3], [0, 4], [1, 5], [2, 6], [3, 7], [4, 8], [5, 9], [8, 10], [9, 11]];

/** Connected pads as [index, name, state, ...]. */
export function pollPads() {
    const out = [];
    const pads = navigator.getGamepads ? navigator.getGamepads() : [];
    for (const p of pads) {
        if (!p || !p.connected) continue;
        let s = 0;
        const pressed = (i) => p.buttons[i] && (p.buttons[i].pressed || p.buttons[i].value > 0.5);
        if (p.mapping === 'standard') {
            for (const [b, bit] of STD) if (pressed(b)) s |= 1 << bit;
        } else {
            for (let i = 0; i < 8; i++) if (pressed(i)) s |= 1 << (4 + i);
        }
        const x = p.axes[0] || 0, y = p.axes[1] || 0;
        if (y < -0.5) s |= 1;
        if (y > 0.5) s |= 2;
        if (x < -0.5) s |= 4;
        if (x > 0.5) s |= 8;
        out.push(p.index, p.id, s);
    }
    return out;
}
