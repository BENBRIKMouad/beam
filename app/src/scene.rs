//! Draws the room on the graphics card, below everything that Slint draws: the wall with the glow of the screen, the
//! floor that mirrors it, the light on people, and the windows beside each other. What is where comes from stage.rs.
use crate::light::Blur;
use anyhow::{Context as _, Result, anyhow, ensure};
use glow::HasContext;
use std::collections::HashMap;
use std::ffi::CStr;

/// So many people can be lit at once.
pub const PEOPLE: usize = 16;
/// So many screens can give light at once: the one that leaves, the one that comes, and one more.
const LIGHTS: usize = 3;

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
    /// What the floor shows of the screen even if nobody is there, and how strong the light on people is.
    pub mirror: f32,
    pub light: f32,
    /// How much of a glow the faces there have. None where nobody stands.
    pub halo: f32,
    /// How far down people stand, where their faces are, and half of how wide their light is.
    pub reach: f32,
    pub faces: f32,
    pub half: f32,
    /// Where each of them stands, and how much light reaches them.
    pub rays: Vec<(f32, f32)>,
    /// How much the light has turned to amber.
    pub amber: f32,
}

#[derive(Clone, Default)]
pub struct Card {
    pub key: String,
    /// Its middle as it hangs there, before anybody looks at it from somewhere.
    pub middle: (f32, f32),
    pub size: (f32, f32),
    pub zoom: f32,
    /// How far it is turned, in radians.
    pub turn: f32,
    pub bright: f32,
    pub there: f32,
    /// How much of it is lost in the distance, where only the wall is left.
    pub haze: f32,
    /// The line around it: how thick, and its colour.
    pub line: f32,
    pub rim: [f32; 4],
    /// Shown while it has no picture.
    pub plain: [f32; 3],
    /// How much of the light in the room comes from it, and the colours of that light.
    pub gives: f32,
    pub light: Blur,
}

impl Card {
    /// Its lower edge as it is seen: both ends of it, how high the card is there, and how much closer the right end is.
    fn foot(&self, eye: Eye) -> ([f32; 4], [f32; 2]) {
        // The same as in the corners of a card.
        let seen = |side: f32, y: f32| {
            let own = side * self.size.0 / 2.0 * self.zoom;
            let w = (1.0 + own * self.turn.sin() / eye.far).max(0.1);
            let there = (self.middle.0 + own * self.turn.cos(), self.middle.1 + y * self.size.1 / 2.0 * self.zoom);
            (eye.at.0 + (there.0 - eye.at.0) / w, eye.at.1 + (there.1 - eye.at.1) / w, w)
        };
        let (left, right) = (seen(-1.0, 1.0), seen(1.0, 1.0));
        let high = (left.1 - seen(-1.0, -1.0).1 + right.1 - seen(1.0, -1.0).1) / 2.0;
        ([left.0, left.1, right.0, right.1], [high, left.2 / right.2])
    }
}

/// From where one looks at the cards, and from how far.
#[derive(Clone, Copy, Default)]
pub struct Eye {
    pub at: (f32, f32),
    pub far: f32,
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
    card: Program,
    corners: glow::VertexArray,
    /// The few colours of each light.
    blurs: [glow::Texture; LIGHTS],
    pictures: HashMap<String, Picture>,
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
uniform float scale, base, dark, glow, mirror, light, halo, reach, faces, half_ray, amber, bend, round_by;
uniform vec3 wall, ground;
uniform vec2 rays[16];
uniform int count;
// Each screen that gives light: the ends of its lower edge, its height, how much closer its right end is, how much light
// it gives, and how often its picture can be halved.
uniform vec4 edges[3], screens[3];
uniform sampler2D blur0, blur1, blur2, picture0, picture1, picture2;

float grain(vec2 p) {
    return fract(52.9829189 * fract(dot(p, vec2(0.06711056, 0.00583715))));
}
// How much of a soft box there is, as if it had been blurred by `soft`.
float within(float x, float from, float to, float soft) {
    return 0.5 * (tanh((x - from) / soft * 1.2) - tanh((x - to) / soft * 1.2));
}
vec3 soft_color(sampler2D blur, vec2 uv) {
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
Floor floor_of(vec4 ends, vec4 screen) {
    Floor f = Floor(0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    float left = ends.x, wide = max(ends.z - ends.x, 1.0), high = max(screen.x, 1.0), closer = screen.y;
    // The screen bends a little, and the floor begins right below it.
    float along = clamp((at.x - left) / wide, 0.0, 1.0);
    float bent = along * closer / (1.0 - along + along * closer) * 2.0 - 1.0;
    float edge = mix(ends.y, ends.w, along) - bend * high * (1.0 - bent * bent);
    // It follows the round corners, except for their very ends.
    float turn = round_by * high, end = turn * 0.3, in_by = min(at.x - left, left + wide - at.x);
    float round_part = clamp(turn - in_by, 0.0, turn - end);
    edge -= turn - sqrt(turn * turn - round_part * round_part);
    // It begins a little higher, below the edge of the screen, so that nothing dark is left between them.
    f.begins = screen.z > 0.0 ? clamp(at.y - edge + 1.5 * scale, 0.0, 1.0) : 0.0;
    if (f.begins <= 0.0) return f;
    // Where people stand stays the same, also if the screen is further back.
    f.deep = max(reach + base - (ends.y + ends.w) * 0.5, 1.0);
    f.down = max(at.y - edge, 0.0);
    f.far = f.down / f.deep;
    // The floor mirrors the screen: sharp where it stands, and softer further away.
    float spread = wide * (1.0 + 0.16 * f.far);
    float u = (at.x - left - wide * 0.5) / spread + 0.5;
    f.side = min(u, 1.0 - u) * spread;
    u = clamp(u, 0.0, 1.0);
    f.u = u * closer / (1.0 - u + u * closer);
    // The sides are clear only where they touch the screen, and fade out softly right after that.
    float soft = scale * (2.0 + 30.0 * (1.0 - exp(-f.down / (28.0 * scale))) + 70.0 * f.far);
    float over = smoothstep(-soft, soft * 1.5, f.side);
    // Beside that it fades in from above, or a straight line would begin at each corner.
    f.fades = smoothstep(0.0, 1.0, (f.down + scale) / (max(end - in_by, 0.0) * 1.6 + scale));
    over *= f.fades;
    float shiny = 0.62 * exp(-f.down / (high * 0.11)) + 0.38 * (1.0 - smoothstep(0.0, high * 0.62, f.down));
    f.much = screen.z * over * shiny;
    return f;
}
// The light of one screen. It is always right around and below that screen, wherever it is on its way. `share` is less
// than 1 where the light of another one falls too, so that it does not get brighter there. `part` is its part of all.
vec3 shine(vec3 room, vec4 ends, vec4 screen, Floor f, float share, float part, sampler2D blur, sampler2D picture) {
    float left = ends.x, wide = max(ends.z - ends.x, 1.0), high = max(screen.x, 1.0), gives = screen.z;
    if (gives <= 0.0) return room;
    float foot = (ends.y + ends.w) * 0.5, center = left + wide * 0.5;

    // The glow around the screen: close and strong, and a wide one that is weak.
    vec2 middle = vec2(center, foot - high * 0.5);
    vec2 uv = (at - middle) / (vec2(wide, high) * 1.16) + 0.5;
    float close = high * 0.17;
    float near = within(at.x, left - wide * 0.06, left + wide * 1.06, close) * within(at.y, foot - high * 1.07, foot + high * 0.07, close);
    vec2 off = max(abs(at - middle) - vec2(wide, high) * 0.5, 0.0);
    float around = exp(-length(off) / (high * 0.42));
    room = lit(room, warm(soft_color(blur, uv)), gives * glow * (0.72 * near + 0.34 * around));

    if (f.begins > 0.0) {
        vec3 behind = room;
        float down = f.down, far = f.far, u = f.u;
        // Seen from so low, all of the picture lies between the screen and the people.
        float v = 1.0 - down / (f.deep * 1.42);
        // A small picture is as soft here as a large one.
        float real = float(textureSize(picture, 0).x);
        float level = clamp(log2(1.0 + down / scale * 0.55) + 1.2 + min(log2(real / wide), 0.0), 0.0, screen.w);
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
        room = lit(room, back, mirror * f.much * share * (1.0 - 0.42 * glare * glare));

        float ray = 0.0, ring = 0.0;
        float many = float(max(count, 1));
        for (int i = 0; i < count; i++) {
            // Each has a part of the screen, with a little gap between them.
            float from = left + wide * float(i) / many, to = left + wide * (float(i) + 1.0) / many;
            float gap = count > 1 ? wide * 0.010 : wide * 0.004;
            float lead = min(far, 1.0);
            float near_x = mix(from + gap, rays[i].x - half_ray, lead), far_x = mix(to - gap, rays[i].x + half_ray, lead);
            float blurred = scale * (2.0 + 30.0 * far);
            float inside = smoothstep(-blurred, blurred, at.x - near_x) * smoothstep(-blurred, blurred, far_x - at.x);
            float fade = 1.0 - smoothstep(0.62, 1.28, far);
            // Brightest where it leaves the screen.
            float strong = (0.62 + 0.38 * exp(-down / (22.0 * scale))) * (1.0 - 0.30 * lead);
            ray = max(ray, rays[i].y * inside * fade * strong);
            // It gathers around their feet.
            vec2 feet = (at - vec2(rays[i].x, mix(base + reach, faces + 30.0 * scale, halo))) / vec2(half_ray * 1.75, mix(12.0, 17.0, halo) * scale);
            ring = max(ring, rays[i].y * exp(-dot(feet, feet) * 1.5));
        }
        vec3 beam = min(mix(back, pool, 0.40) * 1.15 + 0.05 * dark, 1.0);
        room = lit(room, beam, part * light * ray * f.fades);
        vec3 middle_color = warm(rich(texture(blur, clamp(vec2(u, 0.52), 0.0, 1.0)).rgb, 1.35, 1.0));
        room = lit(room, mix(middle_color, vec3(1.0), 0.25), part * light * 0.42 * ring);
        room = mix(behind, room, f.begins);
    }
    // Faces in the light have a glow of their own.
    for (int i = 0; i < count; i++) {
        float away = max(length(at - vec2(rays[i].x, faces - 5.0 * scale)) - 27.0 * scale, 0.0);
        vec3 skin = mix(vec3(1.0, 0.85, 0.75), soft_color(blur, vec2((float(i) + 0.5) / float(count), 0.8)), 0.45);
        room = lit(room, warm(skin), part * halo * dark * light * rays[i].y * 0.62 * exp(-away / (11.0 * scale)));
    }
    return room;
}
void main() {
    vec3 room = mix(wall, ground, smoothstep(0.0, 260.0 * scale, at.y - base));
    Floor a = floor_of(edges[0], screens[0]), b = floor_of(edges[1], screens[1]), c = floor_of(edges[2], screens[2]);
    float share = max(max(a.much, b.much), c.much) / max(a.much + b.much + c.much, 0.0001);
    vec3 part = vec3(screens[0].z, screens[1].z, screens[2].z);
    part /= max(part.x + part.y + part.z, 1.0);
    room = shine(room, edges[0], screens[0], a, share, part.x, blur0, picture0);
    room = shine(room, edges[1], screens[1], b, share, part.y, blur1, picture1);
    room = shine(room, edges[2], screens[2], c, share, part.z, blur2, picture2);
    // Without the grain, a soft light in the dark would show steps.
    color = vec4(room + (grain(gl_FragCoord.xy) - 0.5) / 255.0 * 1.6, 1.0);
}";

const CARD_CORNERS: &str = "
out vec2 at;
uniform vec2 size, middle, box, eye;
uniform float zoom, turn, far;
void main() {
    vec2 corner = vec2(float(gl_VertexID & 1), float(gl_VertexID >> 1));
    // A little room around it for its soft edge.
    vec2 own = (corner - 0.5) * (box + 6.0);
    at = own + box * 0.5;
    own *= zoom;
    float depth = -own.x * sin(turn);
    vec2 there = middle + vec2(own.x * cos(turn), own.y);
    float w = max(1.0 - depth / far, 0.1);
    vec2 seen = eye + (there - eye) / w;
    vec2 place = vec2(seen.x / size.x * 2.0 - 1.0, 1.0 - seen.y / size.y * 2.0);
    gl_Position = vec4(place * w, 0.0, w);
}";

const CARD: &str = "
in vec2 at;
out vec4 color;
uniform vec2 box;
uniform vec3 plain, wall;
uniform vec4 rim;
uniform float line, bright, there, haze, bend, round_by, has_picture;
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
    vec3 seen = mix(plain, texture(picture, clamp(uv, 0.0, 1.0), -0.6).rgb, has_picture);
    float edge = clamp((line * max(pixel, 1.0) - d) / pixel + 0.5, 0.0, 1.0);
    vec3 all = mix(mix(seen * bright, rim.rgb, edge * rim.a), wall, haze);
    float much = shape * there;
    color = vec4(all * much, much);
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
                "size", "scale", "base", "dark", "glow", "mirror", "light", "halo", "reach", "faces", "half_ray", "amber",
                "bend", "round_by", "wall", "ground", "rays", "count", "edges", "screens", "blur0", "blur1", "blur2", "picture0",
                "picture1", "picture2",
            ],
        )
        .context("the room")?;
        let card = Program::new(
            &gl,
            head,
            CARD_CORNERS,
            CARD,
            &[
                "size",
                "middle",
                "box",
                "eye",
                "zoom",
                "turn",
                "far",
                "plain",
                "wall",
                "rim",
                "line",
                "bright",
                "there",
                "haze",
                "bend",
                "round_by",
                "has_picture",
                "picture",
            ],
        )
        .context("a card")?;
        let corners = unsafe { gl.create_vertex_array() }.map_err(|e| anyhow!(e))?;
        let blur = || unsafe { gl.create_texture() }.map_err(|e| anyhow!(e));
        let blurs = [blur()?, blur()?, blur()?];
        Ok(Self { gl, room, card, corners, blurs, pictures: HashMap::new() })
    }

    /// Takes over a new picture. Four bytes for each pixel.
    pub fn picture(&mut self, key: &str, size: (u32, u32), rgba: &[u8]) {
        if size.0 == 0 || size.1 == 0 || rgba.len() < (size.0 * size.1 * 4) as usize {
            return self.forget(key);
        }
        let gl = &self.gl;
        let before = Before::of(gl);
        unsafe {
            if !self.pictures.contains_key(key) {
                let Ok(texture) = gl.create_texture() else { return };
                self.pictures.insert(key.into(), Picture { texture, levels: 0.0 });
            }
            let Some(picture) = self.pictures.get_mut(key) else { return };
            picture.levels = (size.0.max(size.1) as f32).log2().floor();
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(picture.texture));
            load(gl, size, rgba);
            gl.generate_mipmap(glow::TEXTURE_2D);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR_MIPMAP_LINEAR as i32);
        }
        before.back(gl);
    }

    pub fn forget(&mut self, key: &str) {
        if let Some(picture) = self.pictures.remove(key) {
            unsafe { self.gl.delete_texture(picture.texture) };
        }
    }

    /// The cards in this order, the last one before all others.
    pub fn draw(&self, room: &Room, cards: &[Card], eye: Eye) {
        let gl = &self.gl;
        let before = Before::of(gl);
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
            let mut lights: Vec<&Card> = cards.iter().filter(|c| c.gives > 0.002).collect();
            lights.sort_by(|a, b| b.gives.total_cmp(&a.gives));
            let (mut edges, mut screens) = ([0.0; LIGHTS * 4], [0.0; LIGHTS * 4]);
            for (n, names) in [("blur0", "picture0"), ("blur1", "picture1"), ("blur2", "picture2")].into_iter().enumerate() {
                let (first, own) = (n as u32 * 2, self.blurs[n]);
                gl.uniform_1_i32(p.at(names.0), first as i32);
                gl.uniform_1_i32(p.at(names.1), first as i32 + 1);
                gl.active_texture(glow::TEXTURE0 + first);
                gl.bind_texture(glow::TEXTURE_2D, Some(own));
                let picture = lights.get(n).and_then(|c| self.pictures.get(&c.key));
                if let Some(card) = lights.get(n) {
                    let (size, rgba) = card.light.pixels();
                    load(gl, size, &rgba);
                    let (ends, [high, closer]) = card.foot(eye);
                    edges[n * 4..][..4].copy_from_slice(&ends);
                    screens[n * 4..][..4].copy_from_slice(&[high, closer, card.gives, picture.map_or(0.0, |p| p.levels)]);
                }
                gl.active_texture(glow::TEXTURE1 + first);
                gl.bind_texture(glow::TEXTURE_2D, Some(picture.map_or(own, |p| p.texture)));
            }
            gl.uniform_4_f32_slice(p.at("edges"), &edges);
            gl.uniform_4_f32_slice(p.at("screens"), &screens);
            gl.uniform_2_f32(p.at("size"), room.size.0, room.size.1);
            for (name, value) in [
                ("scale", room.scale),
                ("base", room.base),
                ("dark", room.dark as u8 as f32),
                ("glow", room.glow),
                ("mirror", room.mirror),
                ("light", room.light),
                ("halo", room.halo),
                ("reach", room.reach.max(1.0)),
                ("faces", room.faces),
                ("half_ray", room.half),
                ("amber", room.amber),
                ("bend", crate::light::BEND),
                ("round_by", crate::light::ROUND),
            ] {
                gl.uniform_1_f32(p.at(name), value);
            }
            gl.uniform_3_f32(p.at("wall"), room.wall[0], room.wall[1], room.wall[2]);
            gl.uniform_3_f32(p.at("ground"), room.floor[0], room.floor[1], room.floor[2]);
            let mut rays = [0.0; PEOPLE * 2];
            room.rays.iter().take(PEOPLE).enumerate().for_each(|(n, r)| (rays[n * 2], rays[n * 2 + 1]) = *r);
            gl.uniform_2_f32_slice(p.at("rays"), &rays);
            gl.uniform_1_i32(p.at("count"), room.rays.len().min(PEOPLE) as i32);
            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);

            let p = &self.card;
            gl.use_program(Some(p.program));
            gl.active_texture(glow::TEXTURE0);
            gl.enable(glow::BLEND);
            gl.blend_equation(glow::FUNC_ADD);
            gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
            gl.uniform_1_i32(p.at("picture"), 0);
            gl.uniform_2_f32(p.at("size"), room.size.0, room.size.1);
            gl.uniform_2_f32(p.at("eye"), eye.at.0, eye.at.1);
            gl.uniform_1_f32(p.at("far"), eye.far);
            gl.uniform_1_f32(p.at("bend"), crate::light::BEND);
            gl.uniform_1_f32(p.at("round_by"), crate::light::ROUND);
            gl.uniform_3_f32(p.at("wall"), room.wall[0], room.wall[1], room.wall[2]);
            for card in cards.iter().filter(|c| c.there > 0.002) {
                let picture = self.pictures.get(&card.key);
                gl.bind_texture(glow::TEXTURE_2D, Some(picture.map_or(self.blurs[0], |p| p.texture)));
                gl.uniform_1_f32(p.at("has_picture"), picture.is_some() as u8 as f32);
                gl.uniform_2_f32(p.at("middle"), card.middle.0, card.middle.1);
                gl.uniform_2_f32(p.at("box"), card.size.0, card.size.1);
                for (name, value) in [
                    ("zoom", card.zoom),
                    ("turn", card.turn),
                    ("line", card.line),
                    ("bright", card.bright),
                    ("there", card.there),
                    ("haze", card.haze),
                ] {
                    gl.uniform_1_f32(p.at(name), value);
                }
                gl.uniform_3_f32(p.at("plain"), card.plain[0], card.plain[1], card.plain[2]);
                gl.uniform_4_f32(p.at("rim"), card.rim[0], card.rim[1], card.rim[2], card.rim[3]);
                gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
            }
        }
        before.back(gl);
    }

    /// Only while the window still has its context.
    pub fn end(self) {
        unsafe {
            self.pictures.values().for_each(|p| self.gl.delete_texture(p.texture));
            self.blurs.into_iter().for_each(|b| self.gl.delete_texture(b));
            self.gl.delete_vertex_array(self.corners);
            self.gl.delete_program(self.room.program);
            self.gl.delete_program(self.card.program);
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
    bound: [i32; LIGHTS * 2],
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
