use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{MessageEvent, RtcDataChannelInit, RtcPeerConnection, RtcSdpType, RtcSessionDescriptionInit};
#[wasm_bindgen]
pub struct Peer { pc: RtcPeerConnection, dc: web_sys::RtcDataChannel }
#[wasm_bindgen]
impl Peer {
    pub async fn offer(on: js_sys::Function) -> Result<Peer, JsValue> {
        let pc = RtcPeerConnection::new()?;
        let init = RtcDataChannelInit::new();
        init.set_ordered(false);
        init.set_max_retransmits(0);
        let dc = pc.create_data_channel_with_data_channel_dict("game", &init);
        dc.set_binary_type(web_sys::RtcDataChannelType::Arraybuffer);
        let cb = Closure::<dyn FnMut(MessageEvent)>::new(move |e: MessageEvent| {
            let b = js_sys::Uint8Array::new(&e.data()).to_vec();
            let _ = on.call1(&JsValue::NULL, &JsValue::from(b.len() as u32));
        });
        dc.set_onmessage(Some(cb.as_ref().unchecked_ref()));
        cb.forget();
        let o = JsFuture::from(pc.create_offer()).await?;
        let sdp = js_sys::Reflect::get(&o, &"sdp".into())?.as_string().unwrap();
        let d = RtcSessionDescriptionInit::new(RtcSdpType::Offer);
        d.set_sdp(&sdp);
        JsFuture::from(pc.set_local_description(&d)).await?;
        Ok(Peer { pc, dc })
    }
    pub fn local(&self) -> Option<String> { self.pc.local_description().map(|d| d.sdp()) }
    pub async fn answer(&self, sdp: String) -> Result<(), JsValue> {
        let d = RtcSessionDescriptionInit::new(RtcSdpType::Answer);
        d.set_sdp(&sdp);
        JsFuture::from(self.pc.set_remote_description(&d)).await?;
        Ok(())
    }
    pub fn send(&self, m: &[u8]) -> Result<(), JsValue> { self.dc.send_with_u8_array(m) }
}
