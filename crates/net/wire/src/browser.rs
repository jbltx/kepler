//! The browser's side: its own `WebTransport`, as
//! [decision 6](../../../docs/decisions/0006-transport.md) says. A [`Connection`] is a
//! [`Transport`] for a [`Client`](crate::Client), with the same channels as the native one in
//! `socket`.
//!
//! `web-sys` has `WebTransport` only behind `--cfg=web_sys_unstable_apis`, which every build of the
//! workspace for wasm32 would need. So the few bindings it takes are here. The streams are the
//! stable ones of `web-sys`.

use crate::frame::{FROM_CLIENT, FROM_SERVER, Frames, Whole, frame};
use crate::{Channel, Received, SendError, Transport};
use js_sys::{Array, Object, Promise, Reflect, Uint8Array};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::future::Future;
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    ReadableStream, ReadableStreamDefaultReader, WritableStream, WritableStreamDefaultWriter,
};

/// What a datagram may hold if the browser doesn't say: QUIC's smallest packet, less its headers.
const FALLBACK_DATAGRAM: usize = 1_100;

#[wasm_bindgen]
extern "C" {
    type WebTransport;

    #[wasm_bindgen(constructor, catch)]
    fn new(url: &str, options: &Object) -> Result<WebTransport, JsValue>;
    #[wasm_bindgen(method, getter)]
    fn ready(this: &WebTransport) -> Promise;
    #[wasm_bindgen(method, getter)]
    fn closed(this: &WebTransport) -> Promise;
    #[wasm_bindgen(method, getter)]
    fn datagrams(this: &WebTransport) -> DatagramDuplexStream;
    #[wasm_bindgen(method, js_name = createBidirectionalStream)]
    fn create_bidirectional_stream(this: &WebTransport) -> Promise;
    #[wasm_bindgen(method, js_name = createUnidirectionalStream)]
    fn create_unidirectional_stream(this: &WebTransport) -> Promise;
    #[wasm_bindgen(method, getter, js_name = incomingUnidirectionalStreams)]
    fn incoming_unidirectional_streams(this: &WebTransport) -> ReadableStream;
    #[wasm_bindgen(method)]
    fn close(this: &WebTransport);

    type DatagramDuplexStream;

    #[wasm_bindgen(method, getter)]
    fn readable(this: &DatagramDuplexStream) -> ReadableStream;
    #[wasm_bindgen(method, getter)]
    fn writable(this: &DatagramDuplexStream) -> WritableStream;
    #[wasm_bindgen(method, getter, js_name = maxDatagramSize)]
    fn max_datagram_size(this: &DatagramDuplexStream) -> JsValue;

    type BidirectionalStream;

    #[wasm_bindgen(method, getter)]
    fn readable(this: &BidirectionalStream) -> ReadableStream;
    #[wasm_bindgen(method, getter)]
    fn writable(this: &BidirectionalStream) -> WritableStream;
}

#[derive(Default)]
struct Inbox {
    arrived: VecDeque<Received>,
    closed: bool,
}

type Shared = Rc<RefCell<Inbox>>;

/// Connects to a server at `url`, such as `https://localhost:4433`, whose self-signed certificate
/// has the SHA-256 `certificate_hash`.
///
/// # Errors
/// What the browser says if the server can't be reached or its certificate has another hash.
pub async fn connect(url: &str, certificate_hash: [u8; 32]) -> Result<Connection, JsValue> {
    let hash = Object::new();
    Reflect::set(&hash, &"algorithm".into(), &"sha-256".into())?;
    Reflect::set(
        &hash,
        &"value".into(),
        &Uint8Array::from(&certificate_hash[..]),
    )?;
    let options = Object::new();
    let hashes = Array::of1(&hash);
    Reflect::set(&options, &"serverCertificateHashes".into(), &hashes)?;

    let transport = WebTransport::new(url, &options)?;
    // A failed handshake rejects `closed` too: handle it before `ready` can return the error, or
    // the browser reports an unhandled rejection.
    let inbox = Shared::default();
    let closing = inbox.clone();
    let closed = transport.closed();
    spawn_local(async move {
        let _ = JsFuture::from(closed).await;
        closing.borrow_mut().closed = true;
    });
    JsFuture::from(transport.ready()).await?;
    let ordered: BidirectionalStream = JsFuture::from(transport.create_bidirectional_stream())
        .await?
        .unchecked_into();
    let datagrams = transport.datagrams();
    let max_datagram = datagrams
        .max_datagram_size()
        .as_f64()
        .map_or(FALLBACK_DATAGRAM, |n| n as usize);

    spawn_ended(read_datagrams(datagrams.readable(), inbox.clone()));
    spawn_ended(read_ordered(ordered.readable(), inbox.clone()));
    spawn_ended(read_messages(
        transport.incoming_unidirectional_streams(),
        inbox.clone(),
    ));

    Ok(Connection {
        datagrams: datagrams.writable().get_writer()?,
        ordered: ordered.writable().get_writer()?,
        transport,
        inbox,
        max_datagram,
    })
}

/// The browser's end of a connection. Dropping it closes the connection.
pub struct Connection {
    transport: WebTransport,
    inbox: Shared,
    datagrams: WritableStreamDefaultWriter,
    ordered: WritableStreamDefaultWriter,
    max_datagram: usize,
}

impl Connection {
    /// Whether the connection closed, from either side.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.inbox.borrow().closed
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.transport.close();
    }
}

impl Transport for Connection {
    fn max_datagram(&self) -> usize {
        self.max_datagram
    }

    /// Once the connection closed, sending drops the bytes as a lost datagram would be dropped.
    fn send(&mut self, channel: Channel, bytes: Vec<u8>) -> Result<(), SendError> {
        let max = match channel {
            Channel::Datagram => self.max_datagram,
            Channel::Message | Channel::Ordered => FROM_CLIENT,
        };
        if bytes.len() > max {
            return Err(SendError::TooLarge {
                len: bytes.len(),
                max,
            });
        }
        match channel {
            Channel::Datagram => settle(write(&self.datagrams, &bytes)),
            // The writer queues each write after the last, which keeps the order.
            Channel::Ordered => settle(write(&self.ordered, &frame(&bytes))),
            Channel::Message => {
                let opening = self.transport.create_unidirectional_stream();
                spawn_local(async move {
                    let _ = send_message(opening, &bytes).await;
                });
            }
        }
        Ok(())
    }

    fn receive(&mut self) -> Option<Received> {
        self.inbox.borrow_mut().arrived.pop_front()
    }
}

fn spawn_ended(reading: impl Future<Output = bool> + 'static) {
    spawn_local(async move {
        reading.await;
    });
}

fn write(writer: &WritableStreamDefaultWriter, bytes: &[u8]) -> Promise {
    writer.write_with_chunk(&Uint8Array::from(bytes))
}

/// Waits for a write that may fail once the connection closed, so that the browser doesn't report
/// it as unhandled.
fn settle(promise: Promise) {
    spawn_local(async move {
        let _ = JsFuture::from(promise).await;
    });
}

async fn send_message(opening: Promise, bytes: &[u8]) -> Result<(), JsValue> {
    let stream: WritableStream = JsFuture::from(opening).await?.unchecked_into();
    let writer = stream.get_writer()?;
    JsFuture::from(write(&writer, bytes)).await?;
    JsFuture::from(writer.close()).await?;
    Ok(())
}

/// Calls `each` with every piece the stream gives, until it ends, fails or `each` says stop. True
/// only if it ended.
async fn pieces(stream: ReadableStream, mut each: impl FnMut(&JsValue) -> bool) -> bool {
    let reader: ReadableStreamDefaultReader = stream.get_reader().unchecked_into();
    loop {
        let Ok(result) = JsFuture::from(reader.read()).await else {
            return false;
        };
        let done = Reflect::get(&result, &"done".into()).map(|done| done.is_truthy());
        let value = Reflect::get(&result, &"value".into());
        match (done, value) {
            (Ok(true), _) => return true,
            (Ok(false), Ok(value)) if each(&value) => {}
            _ => {
                settle(reader.cancel());
                return false;
            }
        }
    }
}

fn bytes(value: &JsValue) -> Vec<u8> {
    Uint8Array::new(value).to_vec()
}

fn read_datagrams(stream: ReadableStream, inbox: Shared) -> impl Future<Output = bool> {
    pieces(stream, move |value| {
        inbox.borrow_mut().arrived.push_back(Received {
            channel: Channel::Datagram,
            bytes: bytes(value),
        });
        true
    })
}

fn read_ordered(stream: ReadableStream, inbox: Shared) -> impl Future<Output = bool> {
    let mut frames = Frames::new(FROM_SERVER);
    pieces(stream, move |value| {
        let Ok(messages) = frames.push(&bytes(value)) else {
            return false;
        };
        let mut inbox = inbox.borrow_mut();
        for bytes in messages {
            inbox.arrived.push_back(Received {
                channel: Channel::Ordered,
                bytes,
            });
        }
        true
    })
}

fn read_messages(streams: ReadableStream, inbox: Shared) -> impl Future<Output = bool> {
    pieces(streams, move |stream| {
        // Each on its own, so that a loss delays only its message.
        spawn_local(read_message(stream.clone().unchecked_into(), inbox.clone()));
        true
    })
}

async fn read_message(stream: ReadableStream, inbox: Shared) {
    let whole = Rc::new(RefCell::new(Whole::new(FROM_SERVER)));
    let collecting = whole.clone();
    let ended = pieces(stream, move |value| {
        collecting.borrow_mut().push(&bytes(value))
    })
    .await;
    // A message that broke off or grew too large is dropped.
    if ended {
        let whole = whole.replace(Whole::new(0));
        inbox.borrow_mut().arrived.push_back(Received {
            channel: Channel::Message,
            bytes: whole.into_bytes(),
        });
    }
}
