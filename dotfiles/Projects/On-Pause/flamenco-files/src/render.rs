//! Drawing: instanced rounded shapes, glyphs and pictures, over GLES 3. Coordinates are
//! logical pixels; the renderer knows the scale. When something floats over the window,
//! what's under it is blurred and shows through as glass.

use crate::text::{Art, Fonts, Glyph, Image};
use crate::theme::Rgb;
use glow::HasContext;
use std::collections::HashMap;

const ATLAS: i32 = 2048;
/// Pictures are at most this big on each side, one per layer.
pub const PICTURE: u32 = 256;
const LAYERS: i32 = 160;
const BLURS: usize = 4;

const VERTEX: &str = r#"#version 300 es
layout(location=0) in vec4 a_rect;
layout(location=1) in vec4 a_uv;
layout(location=2) in vec4 a_color;
layout(location=3) in vec4 a_color2;
layout(location=4) in vec4 a_params;
layout(location=5) in vec4 a_clip;
layout(location=6) in vec4 a_extra;  // clip radius, gradient downwards, picture layer
uniform vec2 u_size;
uniform vec3 u_window;              // scale, opacity, corner radius
out vec2 v_pos; out vec2 v_uv; out vec2 v_at; out vec4 v_color;
flat out vec2 v_half; flat out vec4 v_params; flat out vec4 v_clip; flat out vec4 v_extra; flat out vec4 v_arc;
void main() {
    vec2 c = vec2(gl_VertexID & 1, gl_VertexID >> 1);
    float grow = a_params.y < 0.5 ? a_params.z + 0.5 : 0.0;  // soft edges reach outside the shape
    vec2 size = a_rect.zw + 2.0 * grow;
    vec2 at = a_rect.xy - grow + c * size;
    vec2 p = ((at - u_size * 0.5) * u_window.x) / u_size * 2.0;
    gl_Position = vec4(p.x, -p.y, 0.0, 1.0);
    v_at = at;
    v_half = a_rect.zw * 0.5;
    v_pos = (c - 0.5) * size;
    v_uv = mix(a_uv.xy, a_uv.zw, c);
    v_color = mix(a_color, a_color2, a_extra.y > 0.5 ? c.y : c.x);
    v_params = a_params; v_clip = a_clip; v_extra = a_extra; v_arc = a_uv;
}"#;

const FRAGMENT: &str = r#"#version 300 es
precision highp float;
precision highp sampler2DArray;
in vec2 v_pos; in vec2 v_uv; in vec2 v_at; in vec4 v_color;
flat in vec2 v_half; flat in vec4 v_params; flat in vec4 v_clip; flat in vec4 v_extra; flat in vec4 v_arc;
uniform sampler2D u_atlas;
uniform sampler2DArray u_pictures;
uniform sampler2D u_glass;
uniform sampler2D u_photo;
uniform vec2 u_size;
uniform vec3 u_window;
out vec4 o;
float box(vec2 p, vec2 half_size, float r) {
    vec2 q = abs(p) - half_size + r;
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}
void main() {
    float radius = v_params.x, soft = v_params.z, line = v_params.w;
    int kind = int(v_params.y + 0.5);
    if (kind == 1) {                   // glyph
        float a = texture(u_atlas, v_uv).a * v_color.a;
        o = vec4(v_color.rgb * a, a);
    } else if (kind == 2) {            // glyph with its own colors
        vec4 t = texture(u_atlas, v_uv);
        o = vec4(t.rgb * t.a, t.a) * v_color.a;
    } else if (kind == 3) {            // picture
        vec4 t = texture(u_pictures, vec3(v_uv, v_extra.z));
        o = t * v_color.a * clamp(0.5 - box(v_pos, v_half, radius), 0.0, 1.0);
    } else if (kind == 4) {            // glass
        vec3 under = texture(u_glass, gl_FragCoord.xy / u_size).rgb;
        float a = clamp(0.5 - box(v_pos, v_half, radius), 0.0, 1.0) * v_params.z;
        o = vec4(mix(under, v_color.rgb, v_color.a) * a, a);
    } else if (kind == 6) {            // the one big picture
        o = texture(u_photo, v_uv) * v_color.a * clamp(0.5 - box(v_pos, v_half, radius), 0.0, 1.0);
    } else if (kind == 5) {            // part of a ring: from, length in turns
        float r = v_half.x - line * 0.5;
        float turn = fract(atan(v_pos.x, -v_pos.y) / 6.2831853 - v_arc.x);
        float d = abs(length(v_pos) - r) - line * 0.5;
        if (turn > v_arc.y) {          // round ends
            float a0 = v_arc.x * 6.2831853, a1 = (v_arc.x + v_arc.y) * 6.2831853;
            d = min(distance(v_pos, r * vec2(sin(a0), -cos(a0))), distance(v_pos, r * vec2(sin(a1), -cos(a1)))) - line * 0.5;
        }
        float a = clamp(0.5 - d, 0.0, 1.0) * v_color.a;
        o = vec4(v_color.rgb * a, a);
    } else {                           // shape
        float d = box(v_pos, v_half, radius);
        float a;
        if (soft > 0.0) {              // a shadow or glow
            a = 1.0 - smoothstep(-soft, soft, d);
            a *= a;
        } else if (line > 0.0) {       // an outline, inside the edge
            a = clamp(0.5 - d, 0.0, 1.0) * clamp(0.5 + d + line, 0.0, 1.0);
        } else {
            a = clamp(0.5 - d, 0.0, 1.0);
        }
        a *= v_color.a;
        o = vec4(v_color.rgb * a, a);
        // long dark gradients band without a little noise
        o.rgb += (fract(52.9829189 * fract(dot(gl_FragCoord.xy, vec2(0.06711056, 0.00583715)))) - 0.5) / 255.0 * a;
    }
    vec2 half_clip = (v_clip.zw - v_clip.xy) * 0.5;
    o *= clamp(0.5 - box(v_at - v_clip.xy - half_clip, half_clip, v_extra.x), 0.0, 1.0);
    o *= u_window.y * clamp(0.5 - box(v_at - u_size * 0.5, u_size * 0.5, u_window.z), 0.0, 1.0);
}"#;

const WHOLE: &str = r#"#version 300 es
out vec2 v_uv;
void main() {
    v_uv = vec2(gl_VertexID & 1, gl_VertexID >> 1) * 2.0;
    gl_Position = vec4(v_uv * 2.0 - 1.0, 0.0, 1.0);
}"#;

/// Dual Kawase blur: down with mode 0, back up with mode 1. Mode 2 only copies.
const BLUR: &str = r#"#version 300 es
precision highp float;
in vec2 v_uv;
uniform sampler2D u_from;
uniform vec2 u_texel;
uniform int u_mode;
out vec4 o;
vec4 at(float x, float y) { return texture(u_from, v_uv + vec2(x, y) * u_texel); }
void main() {
    if (u_mode == 0) {
        o = (at(0.0, 0.0) * 4.0 + at(-1.0, -1.0) + at(1.0, -1.0) + at(-1.0, 1.0) + at(1.0, 1.0)) / 8.0;
    } else if (u_mode == 1) {
        o = (at(-1.0, 0.0) + at(1.0, 0.0) + at(0.0, -1.0) + at(0.0, 1.0)
           + 2.0 * (at(-0.5, -0.5) + at(0.5, -0.5) + at(-0.5, 0.5) + at(0.5, 0.5))) / 12.0;
    } else {
        o = at(0.0, 0.0);
    }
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
    /// Between two corners, in any order.
    pub fn span(a: (f32, f32), b: (f32, f32)) -> Self {
        Self::new(a.0.min(b.0), a.1.min(b.1), (a.0 - b.0).abs(), (a.1 - b.1).abs())
    }
    pub fn has(&self, (x, y): (f32, f32)) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
    pub fn inset(&self, d: f32) -> Self {
        Self::new(self.x + d, self.y + d, (self.w - 2.0 * d).max(0.0), (self.h - 2.0 * d).max(0.0))
    }
    pub fn center(&self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn moved(&self, dx: f32, dy: f32) -> Self {
        Self::new(self.x + dx, self.y + dy, self.w, self.h)
    }
    pub fn cut(&self, o: Rect) -> Self {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        let (r, b) = (self.right().min(o.right()), self.bottom().min(o.bottom()));
        Self::new(x, y, (r - x).max(0.0), (b - y).max(0.0))
    }
    pub fn touches(&self, o: Rect) -> bool {
        self.x < o.right() && o.x < self.right() && self.y < o.bottom() && o.y < self.bottom()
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
    extra: [f32; 4],
}

#[derive(Clone, Copy)]
struct Slot {
    left: f32,
    top: f32,
    w: f32,
    h: f32,
    uv: [f32; 4],
    color: bool,
}

/// How the whole window is shown, for fading in and out. The radius is logical.
#[derive(Clone, Copy)]
pub struct Look {
    pub scale: f32,
    pub opacity: f32,
    pub radius: f32,
}

/// Premultiplied RGBA. Thumbnails and app icons are at most `PICTURE` on each side.
pub struct Picture {
    pub w: u32,
    pub h: u32,
    pub pixels: Vec<u8>,
}

struct Target {
    frame: glow::Framebuffer,
    texture: glow::Texture,
    w: i32,
    h: i32,
}

/// Text's looks.
#[derive(Clone, Copy)]
pub struct Type {
    pub px: f32,
    pub weight: u16,
    pub mono: bool,
}

pub const fn sans(px: f32, weight: u16) -> Type {
    Type { px, weight, mono: false }
}

pub struct Renderer {
    gl: glow::Context,
    pub fonts: Fonts,
    main: glow::Program,
    blur: glow::Program,
    vao: glow::VertexArray,
    empty: glow::VertexArray,
    atlas: glow::Texture,
    pictures: Option<glow::Texture>,
    layers: HashMap<u64, (i32, u64)>,
    /// what's previewed: texture, key and size
    photo: Option<(glow::Texture, u64, u32, u32)>,
    frame: u64,
    targets: Vec<Target>,
    quads: Vec<Quad>,
    /// quads from here on are over glass
    split: Option<usize>,
    glyphs: HashMap<Glyph, Option<Slot>>,
    // the atlas fills up in rows
    pen: (i32, i32),
    row: i32,
    overflow: bool,
    clip: (Rect, f32),
    /// multiplies the opacity of everything drawn
    pub alpha: f32,
    /// physical pixels per logical one
    pub scale: f32,
    /// scale and shift, for things that pop and slide
    form: (f32, f32, f32),
}

fn rgba(c: Rgb, a: f32) -> [f32; 4] {
    [c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0, a]
}

const ALL: Rect = Rect { x: -1e5, y: -1e5, w: 2e5, h: 2e5 };

unsafe fn compile(gl: &glow::Context, vertex: &str, fragment: &str) -> Result<glow::Program, String> {
    let program = gl.create_program()?;
    for (kind, src) in [(glow::VERTEX_SHADER, vertex), (glow::FRAGMENT_SHADER, fragment)] {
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
    Ok(program)
}

unsafe fn smooth(gl: &glow::Context, kind: u32, min: u32) {
    for (k, v) in [
        (glow::TEXTURE_MIN_FILTER, min),
        (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
        (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
        (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
    ] {
        gl.tex_parameter_i32(kind, k, v as i32);
    }
}

impl Renderer {
    /// The GL context must be current, and stay current for every later call.
    pub fn new(gl: glow::Context, fonts: Fonts) -> Result<Self, String> {
        // SAFETY: plain GL calls on the current context, with sizes that match the data
        unsafe {
            let main = compile(&gl, VERTEX, FRAGMENT)?;
            let blur = compile(&gl, WHOLE, BLUR)?;
            gl.use_program(Some(main));
            for (i, name) in ["u_atlas", "u_pictures", "u_glass", "u_photo"].into_iter().enumerate() {
                gl.uniform_1_i32(gl.get_uniform_location(main, name).as_ref(), i as i32);
            }
            let vao = gl.create_vertex_array()?;
            gl.bind_vertex_array(Some(vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(gl.create_buffer()?));
            let stride = std::mem::size_of::<Quad>() as i32;
            for i in 0..7 {
                gl.enable_vertex_attrib_array(i);
                gl.vertex_attrib_pointer_f32(i, 4, glow::FLOAT, false, stride, i as i32 * 16);
                gl.vertex_attrib_divisor(i, 1);
            }
            let empty = gl.create_vertex_array()?;
            let atlas = gl.create_texture()?;
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(atlas));
            gl.tex_storage_2d(glow::TEXTURE_2D, 1, glow::RGBA8, ATLAS, ATLAS);
            smooth(&gl, glow::TEXTURE_2D, glow::LINEAR);
            gl.enable(glow::BLEND);
            gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
            Ok(Self {
                gl,
                fonts,
                main,
                blur,
                vao,
                empty,
                atlas,
                pictures: None,
                layers: HashMap::new(),
                photo: None,
                frame: 0,
                targets: Vec::new(),
                quads: Vec::new(),
                split: None,
                glyphs: HashMap::new(),
                pen: (0, 0),
                row: 0,
                overflow: false,
                clip: (ALL, 0.0),
                alpha: 1.0,
                scale: 1.0,
                form: (1.0, 0.0, 0.0),
            })
        }
    }

    /// Forget all glyphs: the size changed, or the atlas is full.
    pub fn clear_glyphs(&mut self) {
        self.glyphs.clear();
        self.pen = (0, 0);
        self.row = 0;
        self.overflow = false;
    }

    // ── where and how things are drawn ──

    /// Draw only inside `r` from here on. Returns the old clip, for `unclip`.
    pub fn clip(&mut self, r: Rect, radius: f32) -> (Rect, f32) {
        let (r, k) = (self.place(r), self.scale * self.form.0);
        let new = (r.cut(self.clip.0), (radius * k).min(r.w / 2.0).min(r.h / 2.0).max(0.0));
        std::mem::replace(&mut self.clip, new)
    }

    pub fn unclip(&mut self, old: (Rect, f32)) {
        self.clip = old;
    }

    /// Scale everything drawn next around a point, then shift it. Give the result to `unform`.
    pub fn form(&mut self, around: (f32, f32), scale: f32, dx: f32, dy: f32) -> (f32, f32, f32) {
        let (s, x, y) = self.form;
        let new = (s * scale, x + s * (around.0 * (1.0 - scale) + dx), y + s * (around.1 * (1.0 - scale) + dy));
        std::mem::replace(&mut self.form, new)
    }

    pub fn unform(&mut self, old: (f32, f32, f32)) {
        self.form = old;
    }

    fn still(&self) -> bool {
        self.form.0 == 1.0
    }

    /// Logical to physical. Things at rest sit on whole pixels.
    fn place(&self, r: Rect) -> Rect {
        let (s, x, y) = self.form;
        let k = self.scale;
        let (l, t) = ((r.x * s + x) * k, (r.y * s + y) * k);
        let (w, h) = (r.w * s * k, r.h * s * k);
        if self.still() {
            let (l2, t2) = (l.round(), t.round());
            Rect::new(l2, t2, ((l + w).round() - l2).max(if r.w > 0.0 { 1.0 } else { 0.0 }), ((t + h).round() - t2).max(if r.h > 0.0 { 1.0 } else { 0.0 }))
        } else {
            Rect::new(l, t, w, h)
        }
    }

    /// Everything from here on floats over a blurred copy of what came before.
    pub fn float(&mut self) {
        self.split.get_or_insert(self.quads.len());
    }

    fn push(&mut self, r: Rect, uv: [f32; 4], colors: [[f32; 4]; 2], params: [f32; 4], down: bool, layer: i32) {
        let c = self.clip.0;
        let reach = params[2] + 1.0;
        if r.x > c.right() + reach || r.right() < c.x - reach || r.y > c.bottom() + reach || r.bottom() < c.y - reach || self.alpha <= 0.0 {
            return;
        }
        let fade = |mut v: [f32; 4]| {
            v[3] *= self.alpha;
            v
        };
        self.quads.push(Quad {
            rect: [r.x, r.y, r.w, r.h],
            uv,
            color: fade(colors[0]),
            color2: fade(colors[1]),
            params,
            clip: [c.x, c.y, c.right(), c.bottom()],
            extra: [self.clip.1, down as u8 as f32, layer as f32, 0.0],
        });
    }

    fn shape(&mut self, r: Rect, colors: [[f32; 4]; 2], down: bool, radius: f32, soft: f32, line: f32) {
        let k = self.scale * self.form.0;
        let r = self.place(r);
        let line = if line > 0.0 { (line * k).max(1.0) } else { 0.0 };
        self.push(r, [0.0; 4], colors, [(radius * k).min(r.w / 2.0).min(r.h / 2.0).max(0.0), 0.0, soft * k, line], down, 0);
    }

    pub fn rect(&mut self, r: Rect, radius: f32, color: Rgb, alpha: f32) {
        self.shape(r, [rgba(color, alpha); 2], false, radius, 0.0, 0.0);
    }

    /// From one color to another, across or down.
    pub fn gradient(&mut self, r: Rect, radius: f32, from: (Rgb, f32), to: (Rgb, f32), down: bool) {
        self.shape(r, [rgba(from.0, from.1), rgba(to.0, to.1)], down, radius, 0.0, 0.0);
    }

    pub fn outline(&mut self, r: Rect, radius: f32, width: f32, color: Rgb, alpha: f32) {
        self.shape(r, [rgba(color, alpha); 2], false, radius, 0.0, width);
    }

    /// A shadow or a glow: the shape with edges `soft` wide.
    pub fn glow(&mut self, r: Rect, radius: f32, soft: f32, color: Rgb, alpha: f32) {
        self.shape(r, [rgba(color, alpha); 2], false, radius, soft.max(0.5), 0.0);
    }

    /// What's under it, blurred and tinted. Only after `float`.
    pub fn glass(&mut self, r: Rect, radius: f32, tint: Rgb, strength: f32) {
        let k = self.scale * self.form.0;
        let (r, alpha) = (self.place(r), std::mem::replace(&mut self.alpha, 1.0));
        if alpha > 0.0 {
            self.push(r, [0.0; 4], [rgba(tint, strength); 2], [radius * k, 4.0, alpha, 0.0], false, 0);
        }
        self.alpha = alpha;
    }

    /// Part of a ring, clockwise from the top. `from` and `length` are in turns.
    pub fn ring(&mut self, center: (f32, f32), radius: f32, width: f32, from: f32, length: f32, color: Rgb, alpha: f32) {
        let r = self.place(Rect::new(center.0 - radius, center.1 - radius, radius * 2.0, radius * 2.0));
        let line = width * self.scale * self.form.0;
        self.push(r, [from, length, 0.0, 0.0], [rgba(color, alpha); 2], [0.0, 5.0, 0.0, line], false, 0);
    }

    /// `x` and `baseline` are physical.
    fn glyph(&mut self, mut g: Glyph, x: f32, baseline: f32, color: Rgb, alpha: f32) {
        let still = self.still();
        let (whole, quarter) = if still {
            let quarters = (x * 4.0).round();
            let whole = (quarters / 4.0).floor();
            (whole, (quarters - whole * 4.0) as u8)
        } else {
            (x, 0)
        };
        g.shift = quarter;
        let slot = match self.glyphs.get(&g) {
            Some(s) => *s,
            None => {
                let s = self.fonts.render(g).and_then(|i| self.upload(&i));
                self.glyphs.insert(g, s);
                s
            }
        };
        let Some(s) = slot else { return };
        let k = self.form.0;
        let baseline = if still { baseline.round() } else { baseline };
        let r = Rect::new(whole + s.left * k, baseline - s.top * k, s.w * k, s.h * k);
        self.push(r, s.uv, [rgba(color, alpha); 2], [0.0, if s.color { 2.0 } else { 1.0 }, 0.0, 0.0], false, 0);
    }

    fn at(&self, x: f32, y: f32) -> (f32, f32) {
        ((x * self.form.0 + self.form.1) * self.scale, (y * self.form.0 + self.form.2) * self.scale)
    }

    pub fn width(&mut self, text: &str, t: Type) -> f32 {
        self.fonts.shape(text, t.px * self.scale, t.weight, t.mono).1 / self.scale
    }

    /// One line, with its middle at `y`. Returns its width.
    pub fn text(&mut self, text: &str, x: f32, y: f32, t: Type, color: Rgb, alpha: f32) -> f32 {
        let (glyphs, width) = self.fonts.shape(text, t.px * self.scale, t.weight, t.mono).clone();
        // capitals and digits look centered with the baseline a bit over a third of the size down
        let (px, py) = self.at(x, y + t.px * 0.355);
        for (face, id, dx) in glyphs {
            let g = Glyph { face, id, weight: t.weight, size: (t.px * self.scale * 64.0) as u32, shift: 0, fill: false };
            self.glyph(g, px + dx * self.form.0, py, color, alpha);
        }
        width / self.scale
    }

    pub fn centered(&mut self, text: &str, x: f32, y: f32, t: Type, color: Rgb, alpha: f32) {
        let w = self.width(text, t);
        self.text(text, x - w / 2.0, y, t, color, alpha);
    }

    /// Cut to fit, with "…". Keeps the end of a name when asked, for its extension.
    pub fn fit(&mut self, text: &str, t: Type, max: f32, keep_end: bool) -> String {
        if self.width(text, t) <= max {
            return text.to_owned();
        }
        let chars: Vec<char> = text.chars().collect();
        let tail = if keep_end { 7.min(chars.len() / 3) } else { 0 };
        let end: String = chars[chars.len() - tail..].iter().collect();
        let (mut lo, mut hi) = (0, chars.len() - tail);
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            let s: String = chars[..mid].iter().collect::<String>() + "…" + &end;
            if self.width(&s, t) <= max {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        chars[..lo].iter().collect::<String>().trim_end().to_owned() + "…" + &end
    }

    /// Up to `lines` lines that fit, breaking at spaces and between words where it can.
    pub fn wrap(&mut self, text: &str, t: Type, max: f32, lines: usize, keep_end: bool) -> Vec<String> {
        let mut out = Vec::new();
        for part in text.split('\n') {
            let mut rest = part;
            while out.len() + 1 < lines && self.width(rest, t) > max {
                let (mut cut, mut good) = (0, 0);
                for (i, c) in rest.char_indices() {
                    let end = i + c.len_utf8();
                    if self.width(&rest[..end], t) > max {
                        break;
                    }
                    cut = end;
                    if " -_.".contains(c) {
                        good = end;
                    }
                }
                let cut = if good > cut / 3 { good } else { cut };
                if cut == 0 {
                    break;
                }
                out.push(rest[..cut].trim_end().to_owned());
                rest = rest[cut..].trim_start();
            }
            if out.len() < lines {
                let last = self.fit(rest, t, max, keep_end);
                out.push(last);
            }
        }
        out
    }

    /// Centered on (x, y).
    #[allow(clippy::too_many_arguments)]
    pub fn icon(&mut self, name: &str, x: f32, y: f32, px: f32, fill: bool, weight: u16, color: Rgb, alpha: f32) {
        let g = self.fonts.icon(name, px * self.scale, fill, weight);
        // the icon font's box goes from its baseline up
        let (px0, py0) = self.at(x - px / 2.0, y + px / 2.0);
        self.glyph(g, px0, py0, color, alpha);
    }

    /// One of our own shapes, `px` wide and high.
    pub fn art(&mut self, art: Art, x: f32, y: f32, px: f32, color: Rgb, alpha: f32) {
        let g = self.fonts.art(art, px * self.scale);
        let (x, y) = self.at(x, y);
        self.glyph(g, x, y, color, alpha);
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
        // SAFETY: the area is inside the atlas and `pixels` has w * h * 4 bytes
        unsafe {
            self.gl.active_texture(glow::TEXTURE0);
            self.gl.bind_texture(glow::TEXTURE_2D, Some(self.atlas));
            let data = glow::PixelUnpackData::Slice(Some(&i.pixels));
            self.gl.tex_sub_image_2d(glow::TEXTURE_2D, 0, x, y, w, h, glow::RGBA, glow::UNSIGNED_BYTE, data);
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

    /// Fill `r` with a picture, cropping what doesn't fit its shape. `key` names the
    /// picture for as long as it stays on the graphics card.
    pub fn picture(&mut self, key: u64, p: &Picture, r: Rect, radius: f32, alpha: f32) {
        let Some(layer) = self.layer(key, p) else { return };
        let k = self.scale * self.form.0;
        let q = self.place(r);
        let (w, h) = (p.w as f32 / PICTURE as f32, p.h as f32 / PICTURE as f32);
        let (have, want) = (p.w as f32 / p.h as f32, r.w / r.h);
        let (cx, cy) = if have > want { ((1.0 - want / have) / 2.0, 0.0) } else { (0.0, (1.0 - have / want) / 2.0) };
        let uv = [w * cx, h * cy, w * (1.0 - cx), h * (1.0 - cy)];
        self.push(q, uv, [[1.0, 1.0, 1.0, alpha]; 2], [radius * k, 3.0, 0.0, 0.0], false, layer);
    }

    /// Fill `r` with a picture of any size. There's only one of these at a time; a new
    /// `key` means new contents.
    pub fn photo(&mut self, key: u64, p: &Picture, r: Rect, radius: f32, alpha: f32) {
        if p.w == 0 || p.h == 0 || p.pixels.len() != p.w as usize * p.h as usize * 4 {
            return;
        }
        if self.photo.is_none_or(|(_, k, ..)| k != key) {
            // SAFETY: the texture is made for this size, and `pixels` has w * h * 4 bytes
            unsafe {
                self.gl.active_texture(glow::TEXTURE3);
                let same = self.photo.filter(|(_, _, w, h)| (*w, *h) == (p.w, p.h)).map(|o| o.0);
                let t = match same {
                    Some(t) => t,
                    None => {
                        if let Some((old, ..)) = self.photo.take() {
                            self.gl.delete_texture(old);
                        }
                        let Ok(t) = self.gl.create_texture() else { return };
                        self.gl.bind_texture(glow::TEXTURE_2D, Some(t));
                        self.gl.tex_storage_2d(glow::TEXTURE_2D, 1, glow::RGBA8, p.w as i32, p.h as i32);
                        smooth(&self.gl, glow::TEXTURE_2D, glow::LINEAR);
                        t
                    }
                };
                self.gl.bind_texture(glow::TEXTURE_2D, Some(t));
                let data = glow::PixelUnpackData::Slice(Some(&p.pixels));
                self.gl.tex_sub_image_2d(glow::TEXTURE_2D, 0, 0, 0, p.w as i32, p.h as i32, glow::RGBA, glow::UNSIGNED_BYTE, data);
                self.photo = Some((t, key, p.w, p.h));
            }
        }
        let k = self.scale * self.form.0;
        let q = self.place(r);
        self.push(q, [0.0, 0.0, 1.0, 1.0], [[1.0, 1.0, 1.0, alpha]; 2], [radius * k, 6.0, 0.0, 0.0], false, 0);
    }

    /// Give its memory back.
    pub fn drop_photo(&mut self) {
        if let Some((t, ..)) = self.photo.take() {
            // SAFETY: it's ours, and forgotten here
            unsafe { self.gl.delete_texture(t) };
        }
    }

    fn layer(&mut self, key: u64, p: &Picture) -> Option<i32> {
        if let Some((layer, used)) = self.layers.get_mut(&key) {
            *used = self.frame;
            return Some(*layer);
        }
        const SIZE: i32 = PICTURE as i32;
        if p.w == 0 || p.h == 0 || p.w > PICTURE || p.h > PICTURE || p.pixels.len() != (p.w * p.h * 4) as usize {
            return None;
        }
        let layer = if self.layers.len() < LAYERS as usize {
            self.layers.len() as i32
        } else {
            // the one unused longest, but nothing from this frame
            let (old, (layer, _)) = self.layers.iter().filter(|(_, (_, used))| *used < self.frame).min_by_key(|(_, (_, used))| *used)?;
            let (old, layer) = (*old, *layer);
            self.layers.remove(&old);
            layer
        };
        // each level half the last, with the last pixels repeated past the edge
        let (mut w, mut h, mut level) = (p.w as usize, p.h as usize, p.pixels.clone());
        // SAFETY: every upload is a whole level of one layer, from a buffer of that size
        unsafe {
            self.gl.active_texture(glow::TEXTURE1);
            if self.pictures.is_none() {
                let t = self.gl.create_texture().ok()?;
                self.gl.bind_texture(glow::TEXTURE_2D_ARRAY, Some(t));
                self.gl.tex_storage_3d(glow::TEXTURE_2D_ARRAY, 4, glow::RGBA8, SIZE, SIZE, LAYERS);
                smooth(&self.gl, glow::TEXTURE_2D_ARRAY, glow::LINEAR_MIPMAP_LINEAR);
                self.pictures = Some(t);
            }
            self.gl.bind_texture(glow::TEXTURE_2D_ARRAY, self.pictures);
            for n in 0..4 {
                let side = (SIZE >> n) as usize;
                let mut full = vec![0u8; side * side * 4];
                for y in 0..side.min(h + 1) {
                    for x in 0..side.min(w + 1) {
                        let from = (y.min(h - 1) * w + x.min(w - 1)) * 4;
                        full[(y * side + x) * 4..][..4].copy_from_slice(&level[from..from + 4]);
                    }
                }
                let data = glow::PixelUnpackData::Slice(Some(&full));
                self.gl.tex_sub_image_3d(
                    glow::TEXTURE_2D_ARRAY, n, 0, 0, layer, side as i32, side as i32, 1, glow::RGBA, glow::UNSIGNED_BYTE, data,
                );
                let (nw, nh) = (w.div_ceil(2), h.div_ceil(2));
                let mut next = vec![0u8; nw * nh * 4];
                for y in 0..nh {
                    for x in 0..nw {
                        for c in 0..4 {
                            let px = |x: usize, y: usize| level[(y.min(h - 1) * w + x.min(w - 1)) * 4 + c] as u32;
                            let sum = px(2 * x, 2 * y) + px(2 * x + 1, 2 * y) + px(2 * x, 2 * y + 1) + px(2 * x + 1, 2 * y + 1);
                            next[(y * nw + x) * 4 + c] = ((sum + 2) / 4) as u8;
                        }
                    }
                }
                (w, h, level) = (nw, nh, next);
            }
        }
        self.layers.insert(key, (layer, self.frame));
        Some(layer)
    }

    // ── putting it on screen ──

    fn target(&mut self, i: usize, w: i32, h: i32) -> Result<(), String> {
        if self.targets.get(i).is_some_and(|t| (t.w, t.h) == (w, h)) {
            return Ok(());
        }
        // SAFETY: plain GL calls; the old target is deleted once and forgotten
        unsafe {
            if i < self.targets.len() {
                let old = self.targets.remove(i);
                self.gl.delete_framebuffer(old.frame);
                self.gl.delete_texture(old.texture);
            }
            let texture = self.gl.create_texture()?;
            self.gl.active_texture(glow::TEXTURE2);
            self.gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            self.gl.tex_storage_2d(glow::TEXTURE_2D, 1, glow::RGBA8, w, h);
            smooth(&self.gl, glow::TEXTURE_2D, glow::LINEAR);
            let frame = self.gl.create_framebuffer()?;
            self.gl.bind_framebuffer(glow::FRAMEBUFFER, Some(frame));
            self.gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(texture), 0);
            self.targets.insert(i, Target { frame, texture, w, h });
        }
        Ok(())
    }

    unsafe fn draw(&self, quads: &[Quad], w: i32, h: i32, look: Look) {
        let loc = |n: &str| self.gl.get_uniform_location(self.main, n);
        self.gl.use_program(Some(self.main));
        self.gl.viewport(0, 0, w, h);
        self.gl.uniform_2_f32(loc("u_size").as_ref(), w as f32, h as f32);
        self.gl.uniform_3_f32(loc("u_window").as_ref(), look.scale, look.opacity, look.radius * self.scale);
        self.gl.active_texture(glow::TEXTURE0);
        self.gl.bind_texture(glow::TEXTURE_2D, Some(self.atlas));
        self.gl.active_texture(glow::TEXTURE1);
        self.gl.bind_texture(glow::TEXTURE_2D_ARRAY, self.pictures);
        self.gl.active_texture(glow::TEXTURE3);
        self.gl.bind_texture(glow::TEXTURE_2D, self.photo.map(|p| p.0));
        self.gl.bind_vertex_array(Some(self.vao));
        // Quad is repr(C) and only f32s, so it has no padding
        let bytes = std::slice::from_raw_parts(quads.as_ptr().cast(), std::mem::size_of_val(quads));
        self.gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes, glow::STREAM_DRAW);
        self.gl.draw_arrays_instanced(glow::TRIANGLE_STRIP, 0, 4, quads.len() as i32);
    }

    unsafe fn pass(&self, from: usize, to: Option<usize>, mode: i32, (w, h): (i32, i32)) {
        let (src, loc) = (&self.targets[from], |n: &str| self.gl.get_uniform_location(self.blur, n));
        self.gl.bind_framebuffer(glow::FRAMEBUFFER, to.map(|i| self.targets[i].frame));
        self.gl.viewport(0, 0, w, h);
        self.gl.use_program(Some(self.blur));
        self.gl.bind_vertex_array(Some(self.empty));
        self.gl.active_texture(glow::TEXTURE2);
        self.gl.bind_texture(glow::TEXTURE_2D, Some(src.texture));
        self.gl.uniform_1_i32(loc("u_from").as_ref(), 2);
        self.gl.uniform_1_i32(loc("u_mode").as_ref(), mode);
        self.gl.uniform_2_f32(loc("u_texel").as_ref(), 1.0 / src.w as f32, 1.0 / src.h as f32);
        self.gl.disable(glow::BLEND);
        self.gl.draw_arrays(glow::TRIANGLES, 0, 3);
        self.gl.enable(glow::BLEND);
    }

    /// Draw everything queued. True if the atlas ran out, and the frame needs drawing again.
    pub fn finish(&mut self, width: i32, height: i32, look: Look) -> Result<bool, String> {
        let split = self.split.take();
        let quads = std::mem::take(&mut self.quads);
        if split.is_some() {
            self.target(0, width, height)?;
            for i in 1..=BLURS {
                self.target(i, (width >> i).max(1), (height >> i).max(1))?;
            }
        }
        // SAFETY: plain GL calls on the current context
        unsafe {
            self.gl.bind_framebuffer(glow::FRAMEBUFFER, split.map(|_| self.targets[0].frame));
            self.gl.clear_color(0.0, 0.0, 0.0, 0.0);
            self.gl.clear(glow::COLOR_BUFFER_BIT);
            // the last blur's result must not be read while it's drawn to
            self.gl.active_texture(glow::TEXTURE2);
            self.gl.bind_texture(glow::TEXTURE_2D, None);
            self.draw(&quads[..split.unwrap_or(quads.len())], width, height, look);
            if let Some(at) = split {
                let size = |s: &Self, i: usize| (s.targets[i].w, s.targets[i].h);
                for i in 0..BLURS {
                    self.pass(i, Some(i + 1), 0, size(self, i + 1));
                }
                self.pass(0, None, 2, (width, height));
                for i in (1..BLURS).rev() {
                    self.pass(i + 1, Some(i), 1, size(self, i));
                }
                self.gl.bind_framebuffer(glow::FRAMEBUFFER, None);
                self.gl.active_texture(glow::TEXTURE2);
                self.gl.bind_texture(glow::TEXTURE_2D, Some(self.targets[1].texture));
                self.draw(&quads[at..], width, height, look);
            }
        }
        self.quads = quads;
        self.quads.clear();
        self.clip = (ALL, 0.0);
        self.alpha = 1.0;
        self.form = (1.0, 0.0, 0.0);
        self.frame += 1;
        Ok(std::mem::take(&mut self.overflow))
    }

    /// The frame just drawn, as premultiplied RGBA rows from the top.
    pub fn read_pixels(&self, width: i32, height: i32) -> Vec<u8> {
        let mut rgba = vec![0; (width * height * 4) as usize];
        // SAFETY: the buffer has room for exactly this many RGBA pixels
        unsafe {
            self.gl.read_pixels(0, 0, width, height, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(&mut rgba)));
        }
        rgba.chunks_exact(width as usize * 4).rev().flatten().copied().collect()
    }

    /// Draw what's queued into a picture of its own instead, for a drag's icon.
    pub fn snapshot(&mut self, width: i32, height: i32) -> Result<Vec<u8>, String> {
        let i = BLURS + 1;
        while self.targets.len() < i {
            self.target(self.targets.len(), 1, 1)?;
        }
        self.target(i, width, height)?;
        let quads = std::mem::take(&mut self.quads);
        // SAFETY: plain GL calls on the current context
        let pixels = unsafe {
            self.gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.targets[i].frame));
            self.gl.clear_color(0.0, 0.0, 0.0, 0.0);
            self.gl.clear(glow::COLOR_BUFFER_BIT);
            self.draw(&quads, width, height, Look { scale: 1.0, opacity: 1.0, radius: 0.0 });
            let p = self.read_pixels(width, height);
            self.gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            p
        };
        self.split = None;
        Ok(pixels)
    }
}
