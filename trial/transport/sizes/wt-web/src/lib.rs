use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{ReadableStreamDefaultReader, WebTransport, WebTransportHash, WebTransportOptions, WritableStreamDefaultWriter};
#[wasm_bindgen]
pub async fn echo(url: String, hash: Vec<u8>, m: Vec<u8>) -> Result<u32, JsValue> {
    let opts = WebTransportOptions::new();
    let h = WebTransportHash::new();
    h.set_algorithm("sha-256");
    h.set_value_u8_array(&js_sys::Uint8Array::from(&hash[..]));
    opts.set_server_certificate_hashes(&[h]);
    let wt = WebTransport::new_with_options(&url, &opts)?;
    JsFuture::from(wt.ready()).await?;
    let d = wt.datagrams();
    let w: WritableStreamDefaultWriter = d.writable().get_writer()?;
    JsFuture::from(w.write_with_chunk(&js_sys::Uint8Array::from(&m[..]))).await?;
    let r: ReadableStreamDefaultReader = d.readable().get_reader().unchecked_into();
    let got = JsFuture::from(r.read()).await?;
    let v = js_sys::Reflect::get(&got, &"value".into())?;
    Ok(js_sys::Uint8Array::new(&v).length())
}
