//! What Quill and Vesper share: the Wayland EGL window, drawing, fonts, motion, and
//! reading Flamenco Shell's settings and colors.

pub mod anim;
pub mod color;
mod gpu;
pub mod paths;
pub mod render;
pub mod shell;
pub mod text;

pub use color::Rgb;
pub use gpu::Gpu;
