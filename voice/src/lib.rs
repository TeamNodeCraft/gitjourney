//! gitFighter's announcer: Kokoro-82M (StyleTTS 2 with an iSTFTNet vocoder; hexgrad, Apache-2.0)
//! written out in plain Rust, its weights read from the model's int8 ONNX file (as published at
//! onnx-community/Kokoro-82M-v1.0-ONNX), no ONNX runtime.

pub mod onnx;
pub mod nn;
pub mod kokoro;
pub mod weights;
pub mod gpu;
pub mod g2p;
pub mod announcer;
#[cfg(target_arch = "wasm32")]
pub mod web;
