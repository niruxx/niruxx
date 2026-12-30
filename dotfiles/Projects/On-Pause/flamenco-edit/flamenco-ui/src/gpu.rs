//! The window's drawing surface.

use khronos_egl as egl;
use smithay_client_toolkit::reexports::client::{protocol::wl_surface::WlSurface, Connection, Proxy};

type Error = Box<dyn std::error::Error>;
type Gl = egl::Instance<egl::Static>;

pub struct Gpu<R> {
    pub egl: Gl,
    pub display: egl::Display,
    pub surface: egl::Surface,
    pub window: wayland_egl::WlEglSurface,
    pub renderer: R,
}

impl<R> Gpu<R> {
    pub fn new(
        conn: &Connection,
        surface: &WlSurface,
        width: i32,
        height: i32,
        create: impl FnOnce(glow::Context) -> Result<R, String>,
    ) -> Result<Self, Error> {
        const PLATFORM_WAYLAND: egl::Enum = 0x31D8;
        let egl = Gl::new(egl::Static);
        let native = conn.backend().display_ptr() as egl::NativeDisplayType;
        // SAFETY: the connection, and so the wl_display, lives until the process exits
        let display =
            unsafe { egl.get_platform_display(PLATFORM_WAYLAND, native, &[egl::ATTRIB_NONE])? };
        egl.initialize(display)?;
        egl.bind_api(egl::OPENGL_ES_API)?;
        let config = egl
            .choose_first_config(
                display,
                &[
                    egl::SURFACE_TYPE,
                    egl::WINDOW_BIT,
                    egl::RENDERABLE_TYPE,
                    egl::OPENGL_ES3_BIT,
                    egl::RED_SIZE,
                    8,
                    egl::GREEN_SIZE,
                    8,
                    egl::BLUE_SIZE,
                    8,
                    egl::ALPHA_SIZE,
                    8,
                    egl::NONE,
                ],
            )?
            .ok_or("the graphics driver has no usable OpenGL ES 3 setup")?;
        let context = egl.create_context(
            display,
            config,
            None,
            &[egl::CONTEXT_MAJOR_VERSION, 3, egl::NONE],
        )?;
        let window = wayland_egl::WlEglSurface::new(surface.id(), width, height)?;
        // SAFETY: `window` is kept in Gpu, next to the EGL surface made from it
        let surface = unsafe {
            egl.create_window_surface(display, config, window.ptr() as egl::NativeWindowType, None)?
        };
        egl.make_current(display, Some(surface), Some(surface), Some(context))?;
        // frame callbacks pace us; a blocking swap would freeze a hidden window
        egl.swap_interval(display, 0)?;
        // SAFETY: the context made current above stays current; there is only this one
        let gl = unsafe {
            glow::Context::from_loader_function(|s| {
                egl.get_proc_address(s)
                    .map_or(std::ptr::null(), |p| p as *const _)
            })
        };
        Ok(Self {
            renderer: create(gl)?,
            egl,
            display,
            surface,
            window,
        })
    }
}
