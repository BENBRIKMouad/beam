//! Draws the room on the graphics card, below everything that Slint draws: the wall with the glow of the screen, the
//! floor that mirrors it, the beams of light on it, and the screen itself. What is where comes from stage.rs.
use crate::light::Blur;
use anyhow::{Context as _, Result, anyhow, ensure};
use glow::HasContext;
use std::collections::HashMap;
use std::ffi::CStr;

/// So many beams of light there are.
const BEAMS: usize = 3;

/// Everything here is in pixels of the window, from its upper left corner.
#[derive(Clone, Default)]
pub struct Room {
    pub size: (f32, f32),
    /// How many pixels are one step of Slint.
    pub scale: f32,
    /// Where the wall ends and the floor begins.
    pub base: f32,
    pub wall: [f32; 3],
    pub floor: [f32; 3],
    pub dark: bool,
    pub glow: f32,
    /// What the floor shows of the screen, and how strong the beams are.
    pub mirror: f32,
    pub light: f32,
    /// How far down the beams end, and half of how wide each is there.
    pub reach: f32,
    pub half: f32,
    /// Where each of them ends, and how bright it is.
    pub rays: [(f32, f32); BEAMS],
    /// How much the light has turned to amber.
    pub amber: f32,
}

pub struct Screen {
    pub middle: (f32, f32),
    pub size: (f32, f32),
    pub zoom: f32,
    pub there: f32,
    /// The line around it: how thick, and its colour.
    pub line: f32,
    pub rim: [f32; 3],
    /// The colours of the light that comes from it.
    pub light: Blur,
}

struct Program {
    program: glow::Program,
    places: HashMap<&'static str, glow::UniformLocation>,
}

struct Picture {
    texture: glow::Texture,
    levels: f32,
}

pub struct Scene {
    gl: glow::Context,
    room: Program,
    screen: Program,
    corners: glow::VertexArray,
    /// The few colours of the light.
    blur: glow::Texture,
    picture: Option<Picture>,
}

const CORNERS: &str = "
out vec2 at;
uniform vec2 size;
void main() {
    vec2 corner = vec2(float(gl_VertexID & 1), float(gl_VertexID >> 1));
    at = corner * size;
    gl_Position = vec4(corner.x * 2.0 - 1.0, 1.0 - corner.y * 2.0, 0.0, 1.0);
}";

const ROOM: &str = "
in vec2 at;
out vec4 color;
uniform float scale, base, dark, glow, mirror, light, reach, half_ray, amber, bend, round_by;
uniform vec3 wall, ground;
uniform vec2 rays[3];
// The screen that gives light: its lower left corner, its width and its height, and how often its picture can be halved.
uniform vec4 screen;
uniform float levels;
uniform sampler2D blur, picture;

float grain(vec2 p) {
    return fract(52.9829189 * fract(dot(p, vec2(0.06711056, 0.00583715))));
}
// How much of a soft box there is, as if it had been blurred by `soft`.
float within(float x, float from, float to, float soft) {
    return 0.5 * (tanh((x - from) / soft * 1.2) - tanh((x - to) / soft * 1.2));
}
vec3 soft_color(vec2 uv) {
    vec3 sum = texture(blur, clamp(uv, 0.0, 1.0)).rgb * 2.0;
    vec2 step = vec2(0.045, 0.08);
    for (int i = 0; i < 4; i++) {
        vec2 way = vec2(float(i & 1) * 2.0 - 1.0, float(i >> 1) * 2.0 - 1.0);
        sum += texture(blur, clamp(uv + way * step, 0.0, 1.0)).rgb;
    }
    return sum / 6.0;
}
// Light on something dark adds up. On something bright it can only colour it.
vec3 lit(vec3 below, vec3 by, float much) {
    much = clamp(much, 0.0, 1.0);
    return mix(mix(below, by, much), below + by * much * (1.0 - below), dark);
}
// Light has more colour than what it comes from.
vec3 rich(vec3 c, float much, float gain) {
    float bright = dot(c, vec3(0.3, 0.59, 0.11));
    return clamp((bright + (c - bright) * much) * gain, 0.0, 1.0);
}
vec3 warm(vec3 c) {
    float bright = dot(c, vec3(0.3, 0.59, 0.11));
    return mix(c, vec3(0.96, 0.65, 0.14) * (0.35 + 0.65 * bright), amber);
}
// Where a point is in front of a screen: how much the floor has begun there, how far down that is, also as a part of the
// way to the people, what of the picture lies there, how far it is from the side, how much light has come in
// beside the screen, and how strong the floor mirrors.
struct Floor {
    float begins, down, deep, far, u, side, fades, much;
};
Floor floor_of() {
    Floor f = Floor(0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    float left = screen.x, foot = screen.y, wide = max(screen.z, 1.0), high = max(screen.w, 1.0);
    // The screen bends a little, and the floor begins right below it.
    float along = clamp((at.x - left) / wide, 0.0, 1.0);
    float bent = along * 2.0 - 1.0;
    float edge = foot - bend * high * (1.0 - bent * bent);
    // It follows the round corners, except for their very ends.
    float turn = round_by * high, end = turn * 0.3, in_by = min(at.x - left, left + wide - at.x);
    float round_part = clamp(turn - in_by, 0.0, turn - end);
    edge -= turn - sqrt(turn * turn - round_part * round_part);
    // It begins a little higher, below the edge of the screen, so that nothing dark is left between them.
    f.begins = clamp(at.y - edge + 1.5 * scale, 0.0, 1.0);
    if (f.begins <= 0.0) return f;
    f.deep = max(reach + base - foot, 1.0);
    f.down = max(at.y - edge, 0.0);
    f.far = f.down / f.deep;
    // The floor mirrors the screen: sharp where it stands, and softer further away.
    float spread = wide * (1.0 + 0.16 * f.far);
    float u = (at.x - left - wide * 0.5) / spread + 0.5;
    f.side = min(u, 1.0 - u) * spread;
    f.u = clamp(u, 0.0, 1.0);
    // The sides are clear only where they touch the screen, and fade out softly right after that.
    float soft = scale * (2.0 + 30.0 * (1.0 - exp(-f.down / (28.0 * scale))) + 70.0 * f.far);
    float over = smoothstep(-soft, soft * 1.5, f.side);
    // Beside that it fades in from above, or a straight line would begin at each corner.
    f.fades = smoothstep(0.0, 1.0, (f.down + scale) / (max(end - in_by, 0.0) * 1.6 + scale));
    over *= f.fades;
    float shiny = 0.62 * exp(-f.down / (high * 0.11)) + 0.38 * (1.0 - smoothstep(0.0, high * 0.62, f.down));
    f.much = over * shiny;
    return f;
}
// The light of the screen, right around it and below it.
vec3 shine(vec3 room, Floor f) {
    float left = screen.x, foot = screen.y, wide = max(screen.z, 1.0), high = max(screen.w, 1.0);
    float center = left + wide * 0.5;

    // The glow around the screen: close and strong, and a wide one that is weak.
    vec2 middle = vec2(center, foot - high * 0.5);
    vec2 uv = (at - middle) / (vec2(wide, high) * 1.16) + 0.5;
    float close = high * 0.17;
    float near = within(at.x, left - wide * 0.06, left + wide * 1.06, close) * within(at.y, foot - high * 1.07, foot + high * 0.07, close);
    vec2 off = max(abs(at - middle) - vec2(wide, high) * 0.5, 0.0);
    float around = exp(-length(off) / (high * 0.42));
    room = lit(room, warm(soft_color(uv)), glow * (0.72 * near + 0.34 * around));

    if (f.begins > 0.0) {
        vec3 behind = room;
        float down = f.down, far = f.far, u = f.u;
        // Seen from so low, all of the picture lies between the screen and the people.
        float v = 1.0 - down / (f.deep * 1.42);
        // A small picture is as soft here as a large one.
        float real = float(textureSize(picture, 0).x);
        float level = clamp(log2(1.0 + down / scale * 0.55) + 1.2 + min(log2(real / wide), 0.0), 0.0, levels);
        vec3 seen = vec3(0.0);
        float texel = exp2(level) / real;
        for (int i = -3; i <= 3; i++) {
            vec2 where = vec2(u + float(i) * texel * 0.7, v + float((i * 2) % 3) * texel * 0.5);
            seen += textureLod(picture, clamp(where, 0.0, 1.0), level).rgb;
        }
        seen = warm(rich(seen / 7.0, 1.55, 1.30));
        vec3 pool = warm(rich(texture(blur, clamp(vec2(u, v), 0.0, 1.0)).rgb, 1.35, 1.0));
        // Many windows have dark corners, and those would be spots on the floor.
        float corner = (1.0 - smoothstep(high * 0.03, high * 0.08, f.side)) * exp(-down / (high * 0.05));
        vec3 back = mix(seen, pool, max(smoothstep(0.10, 0.90, far) * 0.85, corner));
        // A white page must not outshine the words that stand there.
        float glare = dot(back, vec3(0.3, 0.59, 0.11));
        room = lit(room, back, mirror * f.much * (1.0 - 0.42 * glare * glare));

        float ray = 0.0, ring = 0.0;
        for (int i = 0; i < 3; i++) {
            // Each has a part of the screen, with a little gap between them.
            float from = left + wide * float(i) / 3.0, to = left + wide * (float(i) + 1.0) / 3.0;
            float gap = wide * 0.010;
            float lead = min(far, 1.0);
            float near_x = mix(from + gap, rays[i].x - half_ray, lead), far_x = mix(to - gap, rays[i].x + half_ray, lead);
            float blurred = scale * (2.0 + 30.0 * far);
            float inside = smoothstep(-blurred, blurred, at.x - near_x) * smoothstep(-blurred, blurred, far_x - at.x);
            float fade = 1.0 - smoothstep(0.62, 1.28, far);
            // Brightest where it leaves the screen.
            float strong = (0.62 + 0.38 * exp(-down / (22.0 * scale))) * (1.0 - 0.30 * lead);
            ray = max(ray, rays[i].y * inside * fade * strong);
            // It gathers where it ends.
            vec2 feet = (at - vec2(rays[i].x, base + reach)) / vec2(half_ray * 1.75, 12.0 * scale);
            ring = max(ring, rays[i].y * exp(-dot(feet, feet) * 1.5));
        }
        vec3 beam = min(mix(back, pool, 0.40) * 1.15 + 0.05 * dark, 1.0);
        room = lit(room, beam, light * ray * f.fades);
        vec3 middle_color = warm(rich(texture(blur, clamp(vec2(u, 0.52), 0.0, 1.0)).rgb, 1.35, 1.0));
        room = lit(room, mix(middle_color, vec3(1.0), 0.25), light * 0.42 * ring);
        room = mix(behind, room, f.begins);
    }
    return room;
}
void main() {
    vec3 room = mix(wall, ground, smoothstep(0.0, 260.0 * scale, at.y - base));
    room = shine(room, floor_of());
    // Without the grain, a soft light in the dark would show steps.
    color = vec4(room + (grain(gl_FragCoord.xy) - 0.5) / 255.0 * 1.6, 1.0);
}";

const SCREEN_CORNERS: &str = "
out vec2 at;
uniform vec2 size, middle, box;
uniform float zoom;
void main() {
    vec2 corner = vec2(float(gl_VertexID & 1), float(gl_VertexID >> 1));
    // A little room around it for its soft edge.
    vec2 own = (corner - 0.5) * (box + 6.0);
    at = own + box * 0.5;
    vec2 there = middle + own * zoom;
    gl_Position = vec4(there.x / size.x * 2.0 - 1.0, 1.0 - there.y / size.y * 2.0, 0.0, 1.0);
}";

const SCREEN: &str = "
in vec2 at;
out vec4 color;
uniform vec2 box;
uniform vec3 rim;
uniform float line, there, bend, round_by;
uniform sampler2D picture;
void main() {
    float along = clamp(at.x / box.x, 0.0, 1.0) * 2.0 - 1.0;
    float deep = bend * box.y * (1.0 - along * along);
    float r = round_by * box.y;
    vec2 inside = vec2(min(at.x, box.x - at.x), min(at.y, box.y - at.y) - deep);
    float d = inside.x < r && inside.y < r ? r - length(vec2(r) - inside) : min(inside.x, inside.y);
    float pixel = max(fwidth(d), 0.0001);
    float shape = clamp(d / pixel + 0.5, 0.0, 1.0);
    if (shape <= 0.0) discard;
    // The picture bends with the screen, and nothing of it is cut off.
    vec2 uv = vec2(at.x / box.x, (at.y - deep) / (box.y - 2.0 * deep));
    vec3 seen = texture(picture, clamp(uv, 0.0, 1.0), -0.6).rgb;
    float edge = clamp((line * max(pixel, 1.0) - d) / pixel + 0.5, 0.0, 1.0);
    float much = shape * there;
    color = vec4(mix(seen, rim, edge) * much, much);
}";

impl Program {
    fn new(gl: &glow::Context, head: &str, corners: &str, pixels: &str, names: &[&'static str]) -> Result<Self> {
        unsafe {
            let program = gl.create_program().map_err(|e| anyhow!(e))?;
            let mut parts = Vec::new();
            for (kind, text) in [(glow::VERTEX_SHADER, corners), (glow::FRAGMENT_SHADER, pixels)] {
                let part = gl.create_shader(kind).map_err(|e| anyhow!(e))?;
                gl.shader_source(part, &format!("{head}{text}"));
                gl.compile_shader(part);
                ensure!(gl.get_shader_compile_status(part), "{}", gl.get_shader_info_log(part));
                gl.attach_shader(program, part);
                parts.push(part);
            }
            gl.link_program(program);
            ensure!(gl.get_program_link_status(program), "{}", gl.get_program_info_log(program));
            parts.into_iter().for_each(|part| gl.delete_shader(part));
            let places = names.iter().filter_map(|n| Some((*n, gl.get_uniform_location(program, n)?))).collect();
            Ok(Self { program, places })
        }
    }

    fn at(&self, name: &str) -> Option<&glow::UniformLocation> {
        self.places.get(name)
    }
}

impl Scene {
    pub fn new(load: &dyn Fn(&CStr) -> *const std::ffi::c_void) -> Result<Self> {
        let gl = unsafe { glow::Context::from_loader_function_cstr(|name| load(name)) };
        let version = gl.version();
        ensure!(version.major >= 3, "OpenGL {}.{} is too old", version.major, version.minor);
        let head = if version.is_embedded {
            "#version 300 es\nprecision highp float;\nprecision highp int;\n"
        } else {
            "#version 330 core\n"
        };
        let before = Before::of(&gl);
        let made = Self::make(gl, head);
        if let Ok(scene) = &made {
            before.back(&scene.gl);
        }
        made
    }

    fn make(gl: glow::Context, head: &str) -> Result<Self> {
        let room = Program::new(
            &gl,
            head,
            CORNERS,
            ROOM,
            &[
                "size", "scale", "base", "dark", "glow", "mirror", "light", "reach", "half_ray", "amber", "bend", "round_by",
                "wall", "ground", "rays", "screen", "levels", "blur", "picture",
            ],
        )
        .context("the room")?;
        let screen = Program::new(
            &gl,
            head,
            SCREEN_CORNERS,
            SCREEN,
            &["size", "middle", "box", "zoom", "rim", "line", "there", "bend", "round_by", "picture"],
        )
        .context("the screen")?;
        let corners = unsafe { gl.create_vertex_array() }.map_err(|e| anyhow!(e))?;
        let blur = unsafe { gl.create_texture() }.map_err(|e| anyhow!(e))?;
        Ok(Self { gl, room, screen, corners, blur, picture: None })
    }

    /// Takes over the picture of the screen. Four bytes for each pixel.
    pub fn picture(&mut self, size: (u32, u32), rgba: &[u8]) {
        if size.0 == 0 || size.1 == 0 || rgba.len() < (size.0 * size.1 * 4) as usize {
            return;
        }
        let gl = &self.gl;
        let before = Before::of(gl);
        unsafe {
            let texture = match &self.picture {
                Some(picture) => picture.texture,
                None => match gl.create_texture() {
                    Ok(texture) => texture,
                    Err(_) => return,
                },
            };
            self.picture = Some(Picture { texture, levels: (size.0.max(size.1) as f32).log2().floor() });
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            load(gl, size, rgba);
            gl.generate_mipmap(glow::TEXTURE_2D);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR_MIPMAP_LINEAR as i32);
        }
        before.back(gl);
    }

    pub fn draw(&self, room: &Room, screen: &Screen) {
        let gl = &self.gl;
        let before = Before::of(gl);
        let (width, high) = screen.size;
        // Without a picture there is only its light.
        let (picture, levels) = self.picture.as_ref().map_or((self.blur, 0.0), |p| (p.texture, p.levels));
        unsafe {
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::CULL_FACE);
            gl.disable(glow::STENCIL_TEST);
            gl.disable(glow::SCISSOR_TEST);
            gl.disable(glow::BLEND);
            gl.color_mask(true, true, true, true);
            gl.viewport(0, 0, room.size.0 as i32, room.size.1 as i32);
            gl.bind_vertex_array(Some(self.corners));

            let p = &self.room;
            gl.use_program(Some(p.program));
            gl.uniform_1_i32(p.at("blur"), 0);
            gl.uniform_1_i32(p.at("picture"), 1);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.blur));
            let (size, rgba) = screen.light.pixels();
            load(gl, size, &rgba);
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_2D, Some(picture));
            let (left, foot) = (screen.middle.0 - width / 2.0, screen.middle.1 + high / 2.0);
            gl.uniform_4_f32(p.at("screen"), left, foot, width, high);
            gl.uniform_2_f32(p.at("size"), room.size.0, room.size.1);
            for (name, value) in [
                ("levels", levels),
                ("scale", room.scale),
                ("base", room.base),
                ("dark", room.dark as u8 as f32),
                ("glow", room.glow),
                ("mirror", room.mirror),
                ("light", room.light),
                ("reach", room.reach.max(1.0)),
                ("half_ray", room.half),
                ("amber", room.amber),
                ("bend", crate::light::BEND),
                ("round_by", crate::light::ROUND),
            ] {
                gl.uniform_1_f32(p.at(name), value);
            }
            gl.uniform_3_f32(p.at("wall"), room.wall[0], room.wall[1], room.wall[2]);
            gl.uniform_3_f32(p.at("ground"), room.floor[0], room.floor[1], room.floor[2]);
            gl.uniform_2_f32_slice(p.at("rays"), &room.rays.map(|(x, bright)| [x, bright]).concat());
            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);

            if screen.there > 0.002 {
                let p = &self.screen;
                gl.use_program(Some(p.program));
                gl.enable(glow::BLEND);
                gl.blend_equation(glow::FUNC_ADD);
                gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
                gl.uniform_1_i32(p.at("picture"), 1);
                gl.uniform_2_f32(p.at("size"), room.size.0, room.size.1);
                gl.uniform_2_f32(p.at("middle"), screen.middle.0, screen.middle.1);
                gl.uniform_2_f32(p.at("box"), width, high);
                gl.uniform_3_f32(p.at("rim"), screen.rim[0], screen.rim[1], screen.rim[2]);
                for (name, value) in [
                    ("zoom", screen.zoom),
                    ("line", screen.line),
                    ("there", screen.there),
                    ("bend", crate::light::BEND),
                    ("round_by", crate::light::ROUND),
                ] {
                    gl.uniform_1_f32(p.at(name), value);
                }
                gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
            }
        }
        before.back(gl);
    }

    /// Only while the window still has its context.
    pub fn end(self) {
        unsafe {
            self.picture.into_iter().for_each(|p| self.gl.delete_texture(p.texture));
            self.gl.delete_texture(self.blur);
            self.gl.delete_vertex_array(self.corners);
            self.gl.delete_program(self.room.program);
            self.gl.delete_program(self.screen.program);
        }
    }
}

/// Into the texture that is bound now.
unsafe fn load(gl: &glow::Context, size: (u32, u32), rgba: &[u8]) {
    unsafe {
        gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
        gl.pixel_store_i32(glow::UNPACK_ROW_LENGTH, 0);
        gl.pixel_store_i32(glow::UNPACK_SKIP_ROWS, 0);
        gl.pixel_store_i32(glow::UNPACK_SKIP_PIXELS, 0);
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            glow::RGBA8 as i32,
            size.0 as i32,
            size.1 as i32,
            0,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelUnpackData::Slice(Some(rgba)),
        );
        for (what, how) in [
            (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
            (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
            (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
            (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
        ] {
            gl.tex_parameter_i32(glow::TEXTURE_2D, what, how as i32);
        }
    }
}

/// How Slint had left everything. It goes on from there.
struct Before {
    program: i32,
    corners: i32,
    active: i32,
    bound: [i32; 2],
    view: [i32; 4],
    unpack: [i32; 4],
    on: [(u32, bool); 5],
    blend: [i32; 4],
    sums: [i32; 2],
}

const UNPACK: [u32; 4] = [glow::UNPACK_ALIGNMENT, glow::UNPACK_ROW_LENGTH, glow::UNPACK_SKIP_ROWS, glow::UNPACK_SKIP_PIXELS];

impl Before {
    fn of(gl: &glow::Context) -> Self {
        unsafe {
            let active = gl.get_parameter_i32(glow::ACTIVE_TEXTURE);
            let bound = std::array::from_fn(|unit| {
                gl.active_texture(glow::TEXTURE0 + unit as u32);
                gl.get_parameter_i32(glow::TEXTURE_BINDING_2D)
            });
            let mut view = [0; 4];
            gl.get_parameter_i32_slice(glow::VIEWPORT, &mut view);
            Self {
                program: gl.get_parameter_i32(glow::CURRENT_PROGRAM),
                corners: gl.get_parameter_i32(glow::VERTEX_ARRAY_BINDING),
                active,
                bound,
                view,
                unpack: UNPACK.map(|what| gl.get_parameter_i32(what)),
                on: [glow::DEPTH_TEST, glow::CULL_FACE, glow::STENCIL_TEST, glow::SCISSOR_TEST, glow::BLEND]
                    .map(|what| (what, gl.is_enabled(what))),
                blend: [glow::BLEND_SRC_RGB, glow::BLEND_DST_RGB, glow::BLEND_SRC_ALPHA, glow::BLEND_DST_ALPHA]
                    .map(|what| gl.get_parameter_i32(what)),
                sums: [glow::BLEND_EQUATION_RGB, glow::BLEND_EQUATION_ALPHA].map(|what| gl.get_parameter_i32(what)),
            }
        }
    }

    fn back(self, gl: &glow::Context) {
        let name = |id: i32| std::num::NonZeroU32::new(id as u32);
        unsafe {
            gl.use_program(name(self.program).map(glow::NativeProgram));
            gl.bind_vertex_array(name(self.corners).map(glow::NativeVertexArray));
            for (unit, texture) in self.bound.into_iter().enumerate() {
                gl.active_texture(glow::TEXTURE0 + unit as u32);
                gl.bind_texture(glow::TEXTURE_2D, name(texture).map(glow::NativeTexture));
            }
            gl.active_texture(self.active as u32);
            gl.viewport(self.view[0], self.view[1], self.view[2], self.view[3]);
            UNPACK.into_iter().zip(self.unpack).for_each(|(what, how)| gl.pixel_store_i32(what, how));
            self.on.into_iter().for_each(|(what, on)| if on { gl.enable(what) } else { gl.disable(what) });
            let [a, b, c, d] = self.blend.map(|b| b as u32);
            gl.blend_func_separate(a, b, c, d);
            gl.blend_equation_separate(self.sums[0] as u32, self.sums[1] as u32);
        }
    }
}
