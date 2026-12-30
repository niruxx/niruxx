//! Drawing: one instanced draw call of rounded shapes and glyphs, over GLES 3.

use crate::color::{rgba, Rgb};
use crate::text::{Glyph, Image, Raster};
use glow::HasContext;
use std::collections::HashMap;

const ATLAS: i32 = 2048;

const VERTEX: &str = r#"#version 300 es
layout(location=0) in vec4 a_rect;
layout(location=1) in vec4 a_uv;
layout(location=2) in vec4 a_color;
layout(location=3) in vec4 a_color2;
layout(location=4) in vec4 a_params;
layout(location=5) in vec4 a_clip;
layout(location=6) in float a_clip_radius;
uniform vec2 u_size;
uniform vec3 u_window;              // scale, opacity, corner radius
out vec2 v_pos; out vec2 v_uv; out vec2 v_at; out vec4 v_color;
flat out vec2 v_half; flat out vec4 v_data; flat out vec4 v_params; flat out vec4 v_clip; flat out float v_clip_radius;
void main() {
    vec2 c = vec2(gl_VertexID & 1, gl_VertexID >> 1);
    float grow = a_params.z;        // soft edges reach outside the shape
    vec2 size = a_rect.zw + 2.0 * grow;
    vec2 at = a_rect.xy - grow + c * size;
    vec2 p = ((at - u_size * 0.5) * u_window.x) / u_size * 2.0;
    gl_Position = vec4(p.x, -p.y, 0.0, 1.0);
    v_at = at;
    v_half = a_rect.zw * 0.5;
    v_pos = (c - 0.5) * size;
    v_uv = mix(a_uv.xy, a_uv.zw, c);
    v_data = a_uv;
    v_color = mix(a_color, a_color2, c.x);
    v_params = a_params; v_clip = a_clip; v_clip_radius = a_clip_radius;
}"#;

// v_params: radius (or a line's half width), kind, softness, outline width.
// v_pos is measured from the shape's center, as is everything in v_data.
const FRAGMENT: &str = r#"#version 300 es
precision highp float;
in vec2 v_pos; in vec2 v_uv; in vec2 v_at; in vec4 v_color;
flat in vec2 v_half; flat in vec4 v_data; flat in vec4 v_params; flat in vec4 v_clip; flat in float v_clip_radius;
uniform sampler2D u_atlas;
uniform vec2 u_size;
uniform vec3 u_window;
out vec4 o;
float box(vec2 p, vec2 half_size, float r) {
    vec2 q = abs(p) - half_size + r;
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}
float cover(float d) { return clamp(0.5 - d, 0.0, 1.0); }
void main() {
    float radius = v_params.x, soft = v_params.z, line = v_params.w;
    int kind = int(v_params.y + 0.5);
    if (kind == 3) {                   // the window's own shape and opacity, over the finished frame
        o = vec4(u_window.y * cover(box(v_at - u_size * 0.5, u_size * 0.5, u_window.z)));
        return;
    }
    if (kind == 2) {                   // glyph with its own colors, or a picture
        vec4 t = texture(u_atlas, v_uv);
        o = vec4(t.rgb * t.a, t.a) * v_color.a;
    } else {
        float a = 1.0;
        if (kind == 1) {               // glyph
            a = texture(u_atlas, v_uv).a;
        } else if (kind == 4) {        // line with round ends
            vec2 pa = v_pos - v_data.xy, ba = v_data.zw - v_data.xy;
            float h = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-4), 0.0, 1.0);
            a = cover(length(pa - ba * h) - radius);
        } else if (kind == 5) {        // crescent: a circle less another
            a = cover(max(length(v_pos) - radius, v_data.z - length(v_pos - v_data.xy)));
        } else if (kind == 6) {        // ripple: a soft circle inside a rounded rectangle
            a = cover(box(v_pos, v_half, radius)) * (1.0 - smoothstep(v_data.z * 0.75, v_data.z, length(v_pos - v_data.xy)));
        } else if (kind == 0) {        // shape; 7 is a plain rectangle
            float d = box(v_pos, v_half, radius);
            if (soft > 0.0) {          // a shadow or glow
                a = 1.0 - smoothstep(-soft, soft, d);
                a *= mix(1.0, a, v_data.x);
            } else if (line > 0.0) {   // an outline, inside the edge
                a = cover(d) * cover(-d - line);
            } else {
                a = cover(d);
            }
        }
        a *= v_color.a;
        o = vec4(v_color.rgb * a, a);
    }
    vec2 half_clip = (v_clip.zw - v_clip.xy) * 0.5;
    o *= cover(box(v_at - v_clip.xy - half_clip, half_clip, v_clip_radius));
}"#;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn has(&self, (x, y): (f32, f32)) -> bool {
        self.contains(x, y)
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
    pub fn inset(&self, d: f32) -> Self {
        Self::new(self.x + d, self.y + d, (self.w - 2.0 * d).max(0.0), (self.h - 2.0 * d).max(0.0))
    }
    pub fn grow(&self, by: f32) -> Self {
        Self::new(self.x - by, self.y - by, self.w + 2.0 * by, self.h + 2.0 * by)
    }
    pub fn center(&self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
    pub fn cut(&self, o: Rect) -> Self {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        let (r, b) = ((self.x + self.w).min(o.x + o.w), (self.y + self.h).min(o.y + o.h));
        Self::new(x, y, (r - x).max(0.0), (b - y).max(0.0))
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Quad {
    rect: [f32; 4],
    uv: [f32; 4],
    color: [f32; 4],
    color2: [f32; 4],
    params: [f32; 4],
    clip: [f32; 4],
    clip_radius: f32,
}

/// floats in each field of `Quad`
const FIELDS: [i32; 7] = [4, 4, 4, 4, 4, 4, 1];

/// What's in the atlas
#[derive(PartialEq, Eq, Hash)]
enum Key {
    Glyph(Glyph),
    /// by the size it's shown at
    Picture(u64, u32, u32),
}

/// An image in the atlas, and where it goes from the pen.
#[derive(Clone, Copy)]
pub struct Slot {
    pub left: f32,
    pub top: f32,
    pub w: f32,
    h: f32,
    uv: [f32; 4],
    color: bool,
}

/// How the whole window is shown, for fading in and out.
#[derive(Clone, Copy)]
pub struct Look {
    pub scale: f32,
    pub opacity: f32,
    pub radius: f32,
}

pub struct Renderer {
    gl: glow::Context,
    size_loc: Option<glow::UniformLocation>,
    window_loc: Option<glow::UniformLocation>,
    quads: Vec<Quad>,
    images: HashMap<Key, Option<Slot>>,
    // the atlas fills up in rows
    pen: (i32, i32),
    row: i32,
    overflow: bool,
    /// Nothing is drawn outside this
    pub clip: Rect,
    clip_radius: f32,
    /// Multiplies the opacity of everything drawn
    pub alpha: f32,
    /// For things on a grid: plain rectangles and clips end at whole pixels, so
    /// neighbors have no seams, and pictures aren't smoothed.
    hard: bool,
}

/// Compile and bind the shaders.
///
/// # Safety
/// The caller must keep the matching GLES context current.
unsafe fn program(
    gl: &glow::Context,
    vertex: &str,
    fragment: &str,
) -> Result<glow::Program, String> {
    let program = gl.create_program()?;
    for (kind, src) in [
        (glow::VERTEX_SHADER, vertex),
        (glow::FRAGMENT_SHADER, fragment),
    ] {
        let s = gl.create_shader(kind)?;
        gl.shader_source(s, src);
        gl.compile_shader(s);
        if !gl.get_shader_compile_status(s) {
            return Err(gl.get_shader_info_log(s));
        }
        gl.attach_shader(program, s);
        gl.delete_shader(s);
    }
    gl.link_program(program);
    if !gl.get_program_link_status(program) {
        return Err(gl.get_program_info_log(program));
    }
    gl.use_program(Some(program));
    Ok(program)
}

pub const EVERYWHERE: Rect = Rect { x: -1e5, y: -1e5, w: 2e5, h: 2e5 };

impl Renderer {
    /// For a grid of cells, with edges at whole pixels. See `new`.
    pub fn grid(gl: glow::Context) -> Result<Self, String> {
        let new = Self { hard: true, ..Self::new(gl)? };
        for k in [glow::TEXTURE_MIN_FILTER, glow::TEXTURE_MAG_FILTER] {
            // SAFETY: the context is current, with the atlas bound
            unsafe { new.gl.tex_parameter_i32(glow::TEXTURE_2D, k, glow::NEAREST as i32) };
        }
        Ok(new)
    }

    /// The GL context must be current, and stay current for every later call.
    pub fn new(gl: glow::Context) -> Result<Self, String> {
        let (size_loc, window_loc);
        unsafe {
            let program = program(&gl, VERTEX, FRAGMENT)?;
            size_loc = gl.get_uniform_location(program, "u_size");
            window_loc = gl.get_uniform_location(program, "u_window");

            gl.bind_vertex_array(Some(gl.create_vertex_array()?));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(gl.create_buffer()?));
            for i in 0..FIELDS.len() as u32 {
                gl.enable_vertex_attrib_array(i);
                gl.vertex_attrib_divisor(i, 1);
            }

            gl.bind_texture(glow::TEXTURE_2D, Some(gl.create_texture()?));
            gl.tex_storage_2d(glow::TEXTURE_2D, 1, glow::RGBA8, ATLAS, ATLAS);
            for (k, v) in [
                (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            ] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, k, v as i32);
            }
            gl.enable(glow::BLEND);
            gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
        }
        let new = Self {
            gl,
            size_loc,
            window_loc,
            quads: Vec::new(),
            images: HashMap::new(),
            pen: (0, 0),
            row: 0,
            overflow: false,
            clip: EVERYWHERE,
            clip_radius: 0.0,
            alpha: 1.0,
            hard: false,
        };
        new.point(0);
        Ok(new)
    }

    /// Read quads from the buffer starting at `first` (GLES 3.0 can't say that when drawing).
    fn point(&self, first: i32) {
        let stride = std::mem::size_of::<Quad>() as i32;
        for (i, n) in FIELDS.into_iter().enumerate() {
            // SAFETY: the buffer bound in `new` stays bound, and FIELDS matches Quad
            unsafe { self.gl.vertex_attrib_pointer_f32(i as u32, n, glow::FLOAT, false, stride, first * stride + i as i32 * 16) };
        }
    }

    /// Forget all glyphs: the size changed, or the atlas is full.
    pub fn clear_glyphs(&mut self) {
        self.images.clear();
        self.pen = (0, 0);
        self.row = 0;
        self.overflow = false;
    }

    /// Draw only inside `r` from here on. Returns the old clip, for `unclip`.
    pub fn clip(&mut self, r: Rect, radius: f32) -> (Rect, f32) {
        let old = (self.clip, self.clip_radius);
        (self.clip, self.clip_radius) = (r.cut(old.0), radius.min(r.w / 2.0).min(r.h / 2.0).max(0.0));
        old
    }

    pub fn unclip(&mut self, old: (Rect, f32)) {
        (self.clip, self.clip_radius) = old;
    }

    pub fn visible(&self, r: Rect) -> Rect {
        r.cut(self.clip)
    }

    fn push(&mut self, r: Rect, uv: [f32; 4], colors: [[f32; 4]; 2], params: [f32; 4]) {
        let c = self.clip;
        let mut clip = [c.x, c.y, c.x + c.w, c.y + c.h];
        if self.hard {
            clip = clip.map(f32::round);
        }
        let [color, color2] = colors.map(|[r, g, b, a]| [r, g, b, a * self.alpha]);
        let seen = color[3] > 0.0 || color2[3] > 0.0;
        if seen && r.w > 0.0 && r.h > 0.0 && clip[2] > clip[0] && clip[3] > clip[1] {
            self.quads.push(Quad { rect: [r.x, r.y, r.w, r.h], uv, color, color2, params, clip, clip_radius: self.clip_radius });
        }
    }

    fn shape(&mut self, r: Rect, colors: [[f32; 4]; 2], radius: f32, soft: f32, line: f32) {
        let radius = radius.min(r.w / 2.0).min(r.h / 2.0).max(0.0);
        let plain = self.hard && radius == 0.0 && soft == 0.0 && line == 0.0;
        self.push(r, [1.0, 0.0, 0.0, 0.0], colors, [radius, if plain { 7.0 } else { 0.0 }, soft, line]);
    }

    pub fn rect(&mut self, r: Rect, radius: f32, color: Rgb, alpha: f32) {
        self.shape(r, [rgba(color, alpha); 2], radius, 0.0, 0.0);
    }

    /// Fades from one opacity to another, left to right.
    pub fn gradient(&mut self, r: Rect, radius: f32, color: Rgb, from: f32, to: f32) {
        self.shape(r, [rgba(color, from), rgba(color, to)], radius, 0.0, 0.0);
    }

    pub fn outline(&mut self, r: Rect, radius: f32, width: f32, color: Rgb, alpha: f32) {
        self.shape(r, [rgba(color, alpha); 2], radius, 0.0, width);
    }

    /// A shadow or a glow: the shape with edges `soft` wide.
    pub fn glow(&mut self, r: Rect, radius: f32, soft: f32, color: Rgb, alpha: f32) {
        self.shape(r, [rgba(color, alpha); 2], radius, soft.max(0.5), 0.0);
    }

    /// A fuller glow, that fades evenly.
    pub fn halo(&mut self, r: Rect, radius: f32, soft: f32, color: Rgb, alpha: f32) {
        let radius = radius.min(r.w / 2.0).min(r.h / 2.0).max(0.0);
        self.push(r, [0.0; 4], [rgba(color, alpha); 2], [radius, 0.0, soft.max(0.5), 0.0]);
    }

    /// With round ends.
    pub fn line(&mut self, a: (f32, f32), b: (f32, f32), width: f32, color: Rgb, alpha: f32) {
        let (cx, cy) = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
        let (hw, hh) = ((a.0 - b.0).abs() / 2.0 + width, (a.1 - b.1).abs() / 2.0 + width);
        let ends = [a.0 - cx, a.1 - cy, b.0 - cx, b.1 - cy];
        self.push(Rect::new(cx - hw, cy - hh, 2.0 * hw, 2.0 * hh), ends, [rgba(color, alpha); 2], [width / 2.0, 4.0, 0.0, 0.0]);
    }

    pub fn moon(&mut self, (x, y): (f32, f32), radius: f32, color: Rgb) {
        let r = radius + 1.0;
        let bite = [radius * 0.42, -radius * 0.34, radius * 0.86, 0.0];
        self.push(Rect::new(x - r, y - r, 2.0 * r, 2.0 * r), bite, [rgba(color, 1.0); 2], [radius, 5.0, 0.0, 0.0]);
    }

    /// A circle of `size` around `at`, kept inside `r`.
    pub fn ripple(&mut self, r: Rect, radius: f32, at: (f32, f32), size: f32, color: Rgb, alpha: f32) {
        let (cx, cy) = r.center();
        let radius = radius.min(r.w / 2.0).min(r.h / 2.0).max(0.0);
        self.push(r, [at.0 - cx, at.1 - cy, size, 0.0], [rgba(color, alpha); 2], [radius, 6.0, 0.0, 0.0]);
    }

    /// A glyph's place in the atlas. None if there's nothing to see, or no room.
    pub fn slot(&mut self, fonts: &mut impl Raster, g: Glyph) -> Option<Slot> {
        if let Some(s) = self.images.get(&Key::Glyph(g)) {
            return *s;
        }
        let s = fonts.render(g).and_then(|i| self.upload(&i));
        self.images.insert(Key::Glyph(g), s);
        s
    }

    /// An image from the atlas, with its corner here.
    pub fn image(&mut self, s: Slot, x: f32, y: f32, color: Rgb, alpha: f32) {
        let kind = if s.color { 2.0 } else { 1.0 };
        self.push(Rect::new(x.round(), y.round(), s.w, s.h), s.uv, [rgba(color, alpha); 2], [0.0, kind, 0.0, 0.0]);
    }

    /// A glyph with the pen at `x`, to a quarter of a pixel.
    pub fn glyph(&mut self, fonts: &mut impl Raster, mut g: Glyph, x: f32, baseline: f32, color: Rgb, alpha: f32) {
        let quarters = (x * 4.0).round();
        let whole = (quarters / 4.0).floor();
        g.shift = (quarters - whole * 4.0) as u8;
        if let Some(s) = self.slot(fonts, g) {
            self.image(s, whole + s.left, baseline.round() - s.top, color, alpha);
        }
    }

    /// A picture, kept by `key`.
    pub fn picture(&mut self, key: u64, image: &Image, rect: Rect) {
        // shrunk here to the size it's shown at, as far as the atlas has room for it
        let (w, h) = (rect.w.round().max(1.0), rect.h.round().max(1.0));
        let fit = (1536.0 / w.max(h)).min((1.4e6 / (w * h)).sqrt()).min(1.0);
        let size = |shown: f32, own: u32| ((shown * fit) as u32).clamp(1, own.min(1536));
        let (sw, sh) = (size(w, image.width), size(h, image.height));
        let slot = match self.images.get(&Key::Picture(key, sw, sh)) {
            Some(s) => *s,
            None => {
                let s = if (sw, sh) == (image.width, image.height) { self.upload(image) } else { self.upload(&image.shrink(sw, sh)) };
                if s.is_some() {
                    self.images.insert(Key::Picture(key, sw, sh), s);
                }
                s
            }
        };
        if let Some(s) = slot {
            self.push(Rect::new(rect.x.round(), rect.y.round(), w, h), s.uv, [[1.0; 4]; 2], [0.0, 2.0, 0.0, 0.0]);
        }
    }

    fn upload(&mut self, i: &Image) -> Option<Slot> {
        let (w, h) = (i.width as i32, i.height as i32);
        if w == 0 || h == 0 || w >= ATLAS || h >= ATLAS {
            return None;
        }
        if self.pen.0 + w > ATLAS {
            self.pen = (0, self.pen.1 + self.row + 1);
            self.row = 0;
        }
        if self.pen.1 + h > ATLAS {
            self.overflow = true;
            return None;
        }
        let (x, y) = self.pen;
        unsafe {
            self.gl.tex_sub_image_2d(
                glow::TEXTURE_2D,
                0,
                x,
                y,
                w,
                h,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(&i.pixels)),
            );
        }
        self.pen.0 += w + 1;
        self.row = self.row.max(h);
        let s = ATLAS as f32;
        Some(Slot {
            left: i.left as f32,
            top: i.top as f32,
            w: w as f32,
            h: h as f32,
            uv: [x as f32 / s, y as f32 / s, (x + w) as f32 / s, (y + h) as f32 / s],
            color: i.color,
        })
    }

    /// Draw everything queued, over one color (not yet multiplied by its opacity). True if the atlas ran out, and the frame needs drawing again.
    pub fn finish(&mut self, width: i32, height: i32, [r, g, b, a]: [f32; 4], look: Look) -> bool {
        // last, a quad that fades the whole frame at once: layers must not show through each other
        self.quads.push(Quad {
            rect: [0.0, 0.0, width as f32, height as f32],
            uv: [0.0; 4],
            color: [1.0; 4],
            color2: [1.0; 4],
            params: [0.0, 3.0, 0.0, 0.0],
            clip: [0.0; 4],
            clip_radius: 0.0,
        });
        let count = self.quads.len() as i32 - 1;
        unsafe {
            self.gl.viewport(0, 0, width, height);
            self.gl.clear_color(r * a, g * a, b * a, a);
            self.gl.clear(glow::COLOR_BUFFER_BIT);
            self.gl.uniform_2_f32(self.size_loc.as_ref(), width as f32, height as f32);
            self.gl.uniform_3_f32(self.window_loc.as_ref(), look.scale, look.opacity, look.radius);
            // SAFETY: Quad is repr(C) and only f32s, so it has no padding
            let bytes = std::slice::from_raw_parts(self.quads.as_ptr().cast(), std::mem::size_of_val(&self.quads[..]));
            self.gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes, glow::STREAM_DRAW);
            self.gl.draw_arrays_instanced(glow::TRIANGLE_STRIP, 0, 4, count);
            if look.opacity < 1.0 || look.radius > 0.0 {
                self.gl.blend_func(glow::ZERO, glow::SRC_ALPHA);
                self.point(count);
                if look.opacity < 1.0 || look.scale != 1.0 {
                    self.gl.draw_arrays_instanced(glow::TRIANGLE_STRIP, 0, 4, 1);
                } else {
                    // only the corners change
                    self.gl.enable(glow::SCISSOR_TEST);
                    let c = look.radius.ceil() as i32;
                    for (x, y) in [(0, 0), (width - c, 0), (0, height - c), (width - c, height - c)] {
                        self.gl.scissor(x, y, c, c);
                        self.gl.draw_arrays_instanced(glow::TRIANGLE_STRIP, 0, 4, 1);
                    }
                    self.gl.disable(glow::SCISSOR_TEST);
                }
                self.point(0);
                self.gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
            }
        }
        self.quads.clear();
        (self.clip, self.clip_radius) = (EVERYWHERE, 0.0);
        self.alpha = 1.0;
        std::mem::take(&mut self.overflow)
    }

    /// The frame just drawn, as RGB rows from the top.
    pub fn read_pixels(&self, width: i32, height: i32) -> Vec<u8> {
        let mut rgba = vec![0; (width * height * 4) as usize];
        unsafe {
            self.gl.read_pixels(0, 0, width, height, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(&mut rgba)));
        }
        rgba.chunks_exact(width as usize * 4).rev().flat_map(|r| r.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]])).collect()
    }
}
