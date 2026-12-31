//! A pretend WebRTC camera (WHEP) for the contract tests. Usage: whep_camera <port>
//!
//! Any request but a WHEP offer changes how it behaves: `/drop` ends all connections, `/count` tells how many were made.

use gstreamer::{self as gst, prelude::*};
use gstreamer_sdp as sdp;
use gstreamer_webrtc as rtc;
use pipup_desktop_core::{HttpServer, Reply, Request};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::oneshot;

const VIDEO: &str = "videotestsrc is-live=true ! video/x-raw,width=640,height=360,framerate=25/1 ! videoconvert \
    ! openh264enc complexity=low gop-size=25 ! video/x-h264,profile=constrained-baseline ! h264parse config-interval=-1 \
    ! rtph264pay aggregate-mode=zero-latency ! application/x-rtp,media=video,encoding-name=H264,payload=96 ! rtc. ";
const AUDIO: &str = "audiotestsrc is-live=true ! audioconvert ! audioresample ! opusenc ! rtpopuspay \
    ! application/x-rtp,media=audio,encoding-name=OPUS,payload=111 ! rtc. ";

#[derive(Default)]
struct Camera {
    running: Vec<gst::Pipeline>,
    count: usize,
}

#[tokio::main]
async fn main() {
    gst::init().expect("GStreamer starts");
    let port = std::env::args().nth(1).and_then(|p| p.parse().ok()).expect("give a port");
    let camera = Arc::new(Mutex::new(Camera::default()));
    let server = HttpServer::start(port, true, move |request| {
        let camera = camera.clone();
        Box::pin(async move { serve(request, &camera).await })
    });
    let _server = server.await.expect("the port is free");
    std::future::pending::<()>().await;
}

async fn serve(request: Request, camera: &Mutex<Camera>) -> Reply {
    match request.path.as_str() {
        "/drop" => {
            for old in camera.lock().unwrap().running.drain(..) {
                let _ = old.set_state(gst::State::Null);
            }
            Reply::text(200, "ok")
        }
        "/count" => Reply::text(200, &camera.lock().unwrap().count.to_string()),
        _ => {
            // cameras do not care which exact profile is offered; GStreamer does
            let offer = String::from_utf8_lossy(&request.body);
            let offer: String = offer.lines().filter(|l| !l.starts_with("a=fmtp:")).flat_map(|l| [l, "\r\n"]).collect();
            let sound = if offer.contains("m=audio") { AUDIO } else { "" };
            let pipeline = gst::parse::launch(&format!("webrtcbin name=rtc bundle-policy=max-bundle {VIDEO} {sound}")).expect("it fits together");
            let pipeline = pipeline.downcast::<gst::Pipeline>().expect("several elements make a pipeline");
            {
                let mut camera = camera.lock().unwrap();
                camera.running.push(pipeline.clone());
                camera.count += 1;
            }
            let peer = pipeline.by_name("rtc").expect("named above");
            pipeline.set_state(gst::State::Playing).expect("it starts");
            let offer = sdp::SDPMessage::parse_buffer(offer.as_bytes()).expect("an offer");
            describe(&peer, "set-remote-description", &rtc::WebRTCSessionDescription::new(rtc::WebRTCSDPType::Offer, offer)).await;
            let (tell, made) = oneshot::channel();
            let promise = gst::Promise::with_change_func(move |reply| {
                let answer = reply.ok().flatten().and_then(|r| r.get::<rtc::WebRTCSessionDescription>("answer").ok());
                let _ = tell.send(answer);
            });
            peer.emit_by_name::<()>("create-answer", &[&None::<gst::Structure>, &promise]);
            let Ok(Some(answer)) = made.await else { return Reply::text(500, "no answer") };
            describe(&peer, "set-local-description", &answer).await;
            while peer.property::<rtc::WebRTCICEGatheringState>("ice-gathering-state") != rtc::WebRTCICEGatheringState::Complete {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            let answer = peer.property::<rtc::WebRTCSessionDescription>("local-description").sdp().as_text().expect("text");
            // and they send what they have, whatever was asked for
            let rtpmap = "a=rtpmap:96 H264/90000\r\n";
            let answer = answer.replace(rtpmap, &format!("{rtpmap}a=fmtp:96 packetization-mode=1;profile-level-id=640029\r\n"));
            Reply { status: 201, content_type: "application/sdp", body: answer.into_bytes() }
        }
    }
}

async fn describe(peer: &gst::Element, how: &str, description: &rtc::WebRTCSessionDescription) {
    let (tell, done) = oneshot::channel();
    peer.emit_by_name::<()>(how, &[description, &gst::Promise::with_change_func(move |_| _ = tell.send(()))]);
    let _ = done.await;
}
