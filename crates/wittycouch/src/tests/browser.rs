// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A browser, as far as the relay can tell: a WebRTC peer of its own (`str0m` on the other side)
//! that offers to receive video and audio, opens the `control` and `input` data channels and
//! records what arrives.

use std::{
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Instant,
};
use str0m::{
    Candidate, Event, IceConnectionState, Input, Output, Rtc, RtcConfig,
    change::{SdpAnswer, SdpPendingOffer},
    channel::ChannelId,
    media::{Direction, MediaKind},
    net::{Protocol, Receive},
};
use tokio::{net::UdpSocket, sync::mpsc};

/// What the browser has seen.
#[derive(Default)]
pub struct Seen {
    pub video: Vec<usize>,
    pub audio: Vec<usize>,
    pub control: Vec<String>,
    pub connected: bool,
    pub gone: bool,
}

pub struct Browser {
    pub seen: Arc<Mutex<Seen>>,
    pub send: mpsc::UnboundedSender<Vec<u8>>,
    pub offer: String,
    socket: Option<UdpSocket>,
    rtc: Option<Rtc>,
    pending: Option<SdpPendingOffer>,
    channels: (ChannelId, ChannelId),
    local: SocketAddr,
    inbox: Option<mpsc::UnboundedReceiver<Vec<u8>>>,
}

impl Browser {
    pub async fn new() -> Browser {
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let local = socket.local_addr().unwrap();
        let mut rtc = RtcConfig::new().clear_codecs().enable_h264(true).enable_opus(true, false).build(Instant::now());
        rtc.add_local_candidate(Candidate::host(local, "udp").unwrap());
        let mut api = rtc.sdp_api();
        api.add_media(MediaKind::Video, Direction::RecvOnly, None, None, None);
        api.add_media(MediaKind::Audio, Direction::RecvOnly, None, None, None);
        let control = api.add_channel("control".into());
        let input = api.add_channel("input".into());
        let (offer, pending) = api.apply().expect("an offer");
        let (send, inbox) = mpsc::unbounded_channel();
        Browser {
            seen: Arc::default(),
            send,
            offer: offer.to_sdp_string(),
            socket: Some(socket),
            rtc: Some(rtc),
            pending: Some(pending),
            channels: (control, input),
            local,
            inbox: Some(inbox),
        }
    }

    /// Takes the answer, and starts running.
    pub fn answered(&mut self, answer: &str) {
        let mut rtc = self.rtc.take().unwrap();
        let answer = SdpAnswer::from_sdp_string(answer).expect("an answer that reads");
        rtc.sdp_api().accept_answer(self.pending.take().unwrap(), answer).expect("the answer is taken");
        let socket = self.socket.take().unwrap();
        let (seen, local, (_, input)) = (self.seen.clone(), self.local, self.channels);
        let mut inbox = self.inbox.take().unwrap();
        tokio::spawn(async move {
            let mut buf = vec![0u8; 2048];
            let mut input_open = false;
            loop {
                let wake = loop {
                    match rtc.poll_output() {
                        Ok(Output::Timeout(t)) => break t,
                        Ok(Output::Transmit(x)) => {
                            let _ = socket.send_to(&x.contents, x.destination).await;
                        }
                        Ok(Output::Event(e)) => match e {
                            Event::Connected => seen.lock().unwrap().connected = true,
                            Event::IceConnectionStateChange(IceConnectionState::Disconnected) => {
                                seen.lock().unwrap().gone = true;
                                return;
                            }
                            Event::ChannelOpen(id, _) if id == input => input_open = true,
                            Event::MediaData(m) => {
                                let mut s = seen.lock().unwrap();
                                if m.params.spec().codec == str0m::format::Codec::Opus {
                                    s.audio.push(m.data.len())
                                } else {
                                    s.video.push(m.data.len())
                                }
                            }
                            Event::ChannelData(d) if !d.binary => {
                                seen.lock().unwrap().control.push(String::from_utf8_lossy(&d.data).into_owned())
                            }
                            _ => {}
                        },
                        Err(_) => return,
                    }
                };
                tokio::select! {
                    () = tokio::time::sleep_until(tokio::time::Instant::from_std(wake)) => {
                        if rtc.handle_input(Input::Timeout(Instant::now())).is_err() { return; }
                    }
                    r = socket.recv_from(&mut buf) => {
                        let Ok((n, from)) = r else { continue };
                        let Ok(contents) = buf[..n].try_into() else { continue };
                        let rx = Receive { proto: Protocol::Udp, source: from, destination: local, contents };
                        if rtc.handle_input(Input::Receive(Instant::now(), rx)).is_err() { return; }
                    }
                    m = inbox.recv() => {
                        let Some(m) = m else { return };
                        if input_open && let Some(mut c) = rtc.channel(input) {
                            let _ = c.write(true, &m);
                        }
                    }
                }
            }
        });
    }

    pub async fn until(&self, what: &str, f: impl Fn(&Seen) -> bool) {
        for _ in 0..500 {
            if f(&self.seen.lock().unwrap()) {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("the browser never saw {what}");
    }
}
