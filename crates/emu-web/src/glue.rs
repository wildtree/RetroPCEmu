//! Bindings to js/glue.js (browser services).

use js_sys::{Array, Promise, Uint8Array};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

#[wasm_bindgen(module = "/js/glue.js")]
extern "C" {
    pub fn setup(canvas_id: &str);
    #[wasm_bindgen(js_name = takeKeys)]
    fn take_keys_raw() -> Array;
    #[wasm_bindgen(js_name = setCapture)]
    pub fn set_capture(on: bool);
    /// The machine's mouse: the pointer lock on the canvas, and the motion and
    /// buttons gathered while it is held.
    #[wasm_bindgen(js_name = mouseLock)]
    pub fn mouse_lock();
    #[wasm_bindgen(js_name = mouseUnlock)]
    pub fn mouse_unlock();
    #[wasm_bindgen(js_name = mouseLocked)]
    pub fn mouse_locked() -> bool;
    #[wasm_bindgen(js_name = takeMouse)]
    fn take_mouse_raw() -> Array;
    /// A phone or tablet (the main pointer is a finger).
    #[wasm_bindgen(js_name = touchFirst)]
    pub fn touch_first() -> bool;
    /// A hardware keyboard is attached: 1 yes, 0 no, -1 the host cannot tell.
    #[wasm_bindgen(js_name = hardwareKeyboard)]
    pub fn hardware_keyboard() -> i32;
    #[wasm_bindgen(js_name = setUnsaved)]
    pub fn set_unsaved(on: bool);
    pub fn language() -> String;
    #[wasm_bindgen(js_name = dataBase)]
    pub fn data_base() -> String;
    /// The machine the page's address asks for (`?m=`).
    #[wasm_bindgen(js_name = askedMachine)]
    pub fn asked_machine() -> Option<String>;
    /// An address with `?m=` asks for this machine from now on ("": for none).
    #[wasm_bindgen(js_name = setAskedMachine)]
    pub fn set_asked_machine(name: &str);

    #[wasm_bindgen(js_name = audioRate)]
    pub fn audio_rate() -> f64;
    #[wasm_bindgen(js_name = audioPush)]
    pub fn audio_push(buf: &[f32]);
    #[wasm_bindgen(js_name = audioRunning)]
    pub fn audio_running() -> bool;
    #[wasm_bindgen(js_name = setMuted)]
    pub fn set_muted(on: bool);

    #[wasm_bindgen(js_name = dbPut)]
    fn db_put_raw(key: &str, data: &[u8]) -> Promise;
    #[wasm_bindgen(js_name = dbGet)]
    fn db_get_raw(key: &str) -> Promise;
    #[wasm_bindgen(js_name = dbDelete)]
    fn db_delete_raw(key: &str) -> Promise;
    #[wasm_bindgen(js_name = dbKeys)]
    fn db_keys_raw(prefix: &str) -> Promise;
    #[wasm_bindgen(js_name = prefGet)]
    pub fn pref_get(key: &str) -> Option<String>;
    #[wasm_bindgen(js_name = prefSet)]
    pub fn pref_set(key: &str, v: &str);

    #[wasm_bindgen(js_name = pickFiles)]
    fn pick_files_raw(accept: &str, multiple: bool) -> Promise;
    pub fn download(name: &str, data: &[u8]);
    #[wasm_bindgen(js_name = fetchBytes)]
    fn fetch_bytes_raw(url: &str) -> Promise;
    #[wasm_bindgen(js_name = fetchText)]
    fn fetch_text_raw(url: &str) -> Promise;
    #[wasm_bindgen(js_name = toggleFullscreen)]
    pub fn toggle_fullscreen();
    #[wasm_bindgen(js_name = isFullscreen)]
    pub fn is_fullscreen() -> bool;
    #[wasm_bindgen(js_name = setFullscreen)]
    pub fn set_fullscreen(on: bool);
    /// A short tick under the finger, where the device can (an on-screen key).
    pub fn haptic();
    /// The version a newer page waiting to take over says it is ("" for none).
    #[wasm_bindgen(js_name = updateReady)]
    pub fn update_ready() -> String;
    /// Let the waiting page take over and reload into it.
    #[wasm_bindgen(js_name = applyUpdate)]
    pub fn apply_update();

    #[wasm_bindgen(js_name = pollPads)]
    fn poll_pads_raw() -> Array;

    /// Serial ports (Web Serial): 1 yes, 0 not in this browser, -1 never (the Android app).
    #[wasm_bindgen(js_name = serialSupport)]
    pub fn serial_support() -> i32;
    #[wasm_bindgen(js_name = serialPorts)]
    fn serial_ports_raw() -> Array;
    #[wasm_bindgen(js_name = serialPick)]
    fn serial_pick_raw() -> Promise;
    #[wasm_bindgen(js_name = serialOpen)]
    pub fn serial_open(key: &str) -> u32;
    #[wasm_bindgen(js_name = serialClose)]
    pub fn serial_close(id: u32);
    #[wasm_bindgen(js_name = serialFormat)]
    pub fn serial_format(id: u32, baud: u32, data_bits: u8, parity: &str, stop_bits: u8);
    #[wasm_bindgen(js_name = serialLines)]
    pub fn serial_lines(id: u32, rts: bool, dtr: bool, brk: bool);
    #[wasm_bindgen(js_name = serialSend)]
    pub fn serial_send(id: u32, data: Uint8Array);
    #[wasm_bindgen(js_name = serialTake)]
    pub fn serial_take(id: u32, max: u32) -> Vec<u8>;
    #[wasm_bindgen(js_name = serialState)]
    pub fn serial_state(id: u32) -> u32;
    #[wasm_bindgen(js_name = serialError)]
    pub fn serial_error(id: u32) -> String;
}

/// The serial ports the user let the page use.
pub fn serial_ports() -> Vec<String> {
    serial_ports_raw().iter().filter_map(|k| k.as_string()).collect()
}

/// Let the user pick a serial port in the browser's list (None: cancelled).
pub async fn serial_pick() -> Result<Option<String>, String> {
    match JsFuture::from(serial_pick_raw()).await {
        Ok(k) => Ok(k.as_string().filter(|k| !k.is_empty())),
        Err(e) => Err(e.as_string().unwrap_or_else(|| format!("{:?}", e))),
    }
}

pub struct KeyEv {
    pub code: String,
    pub key: String,
    pub down: bool,
    pub repeat: bool,
    /// Ctrl was held (the event's own flag: a Ctrl pressed elsewhere still counts)
    pub ctrl: bool,
}

/// The pointer-locked mouse's motion since the last call and its buttons
/// (`MOUSE_*` bits).
pub fn take_mouse() -> (f64, f64, u32) {
    let a = take_mouse_raw();
    (a.get(0).as_f64().unwrap_or(0.0), a.get(1).as_f64().unwrap_or(0.0), a.get(2).as_f64().unwrap_or(0.0) as u32)
}

pub fn take_keys() -> Vec<KeyEv> {
    let a = take_keys_raw();
    let mut out = vec![];
    let n = a.length();
    let mut i = 0;
    while i + 5 <= n {
        out.push(KeyEv {
            code: a.get(i).as_string().unwrap_or_default(),
            key: a.get(i + 1).as_string().unwrap_or_default(),
            down: a.get(i + 2).as_bool().unwrap_or(false),
            repeat: a.get(i + 3).as_bool().unwrap_or(false),
            ctrl: a.get(i + 4).as_bool().unwrap_or(false),
        });
        i += 5;
    }
    out
}

pub struct PadEv {
    pub index: u32,
    pub name: String,
    pub state: u32,
}

pub fn poll_pads() -> Vec<PadEv> {
    let a = poll_pads_raw();
    (0..a.length() / 3)
        .map(|k| PadEv {
            index: a.get(k * 3).as_f64().unwrap_or(0.0) as u32,
            name: a.get(k * 3 + 1).as_string().unwrap_or_default(),
            state: a.get(k * 3 + 2).as_f64().unwrap_or(0.0) as u32,
        })
        .collect()
}

fn bytes(v: JsValue) -> Option<Vec<u8>> {
    if v.is_null() || v.is_undefined() {
        None
    } else {
        Some(Uint8Array::new(&v).to_vec())
    }
}

pub async fn db_put(key: &str, data: &[u8]) -> Result<(), String> {
    JsFuture::from(db_put_raw(key, data)).await.map(|_| ()).map_err(|e| format!("{:?}", e))
}

pub async fn db_get(key: &str) -> Option<Vec<u8>> {
    bytes(JsFuture::from(db_get_raw(key)).await.ok()?)
}

pub async fn db_delete(key: &str) {
    let _ = JsFuture::from(db_delete_raw(key)).await;
}

pub async fn db_keys(prefix: &str) -> Vec<String> {
    match JsFuture::from(db_keys_raw(prefix)).await {
        Ok(v) => Array::from(&v).iter().filter_map(|k| k.as_string()).collect(),
        Err(_) => vec![],
    }
}

/// Files the user picked: (name, contents). Empty when cancelled.
pub async fn pick_files(accept: &str, multiple: bool) -> Vec<(String, Vec<u8>)> {
    let Ok(v) = JsFuture::from(pick_files_raw(accept, multiple)).await else { return vec![] };
    let a = Array::from(&v);
    (0..a.length() / 2).filter_map(|k| Some((a.get(k * 2).as_string()?, bytes(a.get(k * 2 + 1))?))).collect()
}

pub async fn fetch_bytes(url: &str) -> Option<Vec<u8>> {
    bytes(JsFuture::from(fetch_bytes_raw(url)).await.ok()?)
}

pub async fn fetch_text(url: &str) -> Option<String> {
    JsFuture::from(fetch_text_raw(url)).await.ok()?.as_string()
}
