//! Native GPU visualizers.
//!
//! The web visualizers in `app/src/lib/visualizer` draw with WebGL 2, which
//! has no compute shaders. This crate holds the ones that simulate real
//! physics: it runs on Metal, Vulkan, and DirectX 12 through `wgpu`, and
//! draws into whatever texture it is given, so it knows nothing about
//! windows.

pub mod events;
pub mod frame;
pub mod levels;
pub mod particles;
