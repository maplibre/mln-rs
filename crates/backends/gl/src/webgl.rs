//! WebGL2 commands for one context. JavaScript owns the objects and gives
//! each a slot in its table. Only the slot crosses the boundary on a draw.
//! The state cache and GL resource lifetimes are shared with native GL.

use std::cell::Cell;
use std::num::NonZeroU32;

use wasm_bindgen::prelude::*;
pub(crate) use web_sys::WebGl2RenderingContext as gl;
use web_sys::WebGlFramebuffer;

#[wasm_bindgen(module = "/src/webgl.js")]
extern "C" {
    #[wasm_bindgen(js_name = resetHostState)]
    pub(crate) fn reset_host_state(gl: &gl);

    type Driver;

    #[wasm_bindgen(constructor)]
    fn new(context: &gl) -> Driver;
    #[wasm_bindgen(method)]
    fn execute(this: &Driver, words: &[u32]);
    #[wasm_bindgen(method)]
    fn create(this: &Driver, kind: u32) -> u32;
    #[wasm_bindgen(method)]
    fn framebuffer(this: &Driver, slot: u32) -> WebGlFramebuffer;

    #[wasm_bindgen(method)]
    fn source(this: &Driver, shader: u32, source: &str);
    #[wasm_bindgen(method)]
    fn compile(this: &Driver, shader: u32);
    #[wasm_bindgen(method)]
    fn compiled(this: &Driver, shader: u32) -> bool;
    #[wasm_bindgen(method, js_name = shaderLog)]
    fn shader_log(this: &Driver, shader: u32) -> String;
    #[wasm_bindgen(method)]
    fn attach(this: &Driver, program: u32, shader: u32);
    #[wasm_bindgen(method)]
    fn link(this: &Driver, program: u32);
    #[wasm_bindgen(method)]
    fn parameter(this: &Driver, program: u32, name: u32) -> i32;
    #[wasm_bindgen(method, js_name = programLog)]
    fn program_log(this: &Driver, program: u32) -> String;
    #[wasm_bindgen(method, js_name = blockName)]
    fn block_name(this: &Driver, program: u32, index: u32) -> String;
    #[wasm_bindgen(method, js_name = blockParameter)]
    fn block_parameter(this: &Driver, program: u32, index: u32, name: u32) -> i32;
    #[wasm_bindgen(method)]
    fn uniform(this: &Driver, program: u32, name: &str) -> u32;
    #[wasm_bindgen(method)]
    fn attribute(this: &Driver, program: u32, name: &str) -> i32;
}

pub(crate) struct Gl {
    pub(crate) raw: gl,
    driver: Driver,
    words: Cell<Vec<u32>>,
}

// Zero binds the default object. The table reuses a slot only once replay
// reaches its deletion, after all queued uses of the previous object.
macro_rules! objects {
    ($($name:ident, $create:ident, $kind:literal;)*) => {$(
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(crate) struct $name(NonZeroU32);

        impl Word for $name {
            fn word(self) -> u32 { self.0.get() }
        }

        impl Gl {
            pub(crate) unsafe fn $create(&self) -> Result<$name, String> {
                NonZeroU32::new(self.driver.create($kind))
                    .map($name)
                    .ok_or_else(|| concat!("WebGL2 failed to ", stringify!($create)).to_owned())
            }
        }
    )*};
}

objects! {
    BufferID, create_buffer, 1;
    TextureID, create_texture, 2;
    SamplerID, create_sampler, 3;
    VertexArrayID, create_vertex_array, 4;
    FramebufferID, create_framebuffer, 5;
    ProgramID, create_program, 6;
}

#[derive(Clone, Copy)]
pub(crate) struct ShaderID(NonZeroU32);
pub(crate) struct UniformLocationID(NonZeroU32);

// Each command starts with its opcode in Driver.execute, followed by
// one word per argument. Float arguments keep their IEEE 754 bits.
trait Word {
    fn word(self) -> u32;
}

impl Word for u32 {
    fn word(self) -> u32 {
        self
    }
}
impl Word for i32 {
    fn word(self) -> u32 {
        self as u32
    }
}
impl Word for bool {
    fn word(self) -> u32 {
        self.into()
    }
}
impl Word for f32 {
    fn word(self) -> u32 {
        self.to_bits()
    }
}
impl Word for f64 {
    fn word(self) -> u32 {
        (self as f32).to_bits()
    }
}
impl<T: Word> Word for Option<T> {
    fn word(self) -> u32 {
        self.map_or(0, Word::word)
    }
}
impl Word for &UniformLocationID {
    fn word(self) -> u32 {
        self.0.get()
    }
}
impl Word for ShaderID {
    fn word(self) -> u32 {
        self.0.get()
    }
}

macro_rules! commands {
    ($($op:literal $name:ident($($arg:ident: $ty:ty),*);)*) => {$(
        #[inline]
        pub(crate) unsafe fn $name(&self, $($arg: $ty),*) {
            self.record(&[$op, $($arg.word()),*]);
        }
    )*};
}

impl Gl {
    pub(crate) fn new(raw: gl) -> Self {
        // WebGL requires an explicit request before filtering or blending
        // floating-point textures, even where the extension is supported.
        let _ = raw.get_extension("OES_texture_float_linear");
        let _ = raw.get_extension("EXT_float_blend");
        let driver = Driver::new(&raw);
        Self { raw, driver, words: Cell::default() }
    }

    #[inline]
    fn record(&self, command: &[u32]) {
        let mut words = self.words.take();
        words.extend_from_slice(command);
        self.words.set(words);
    }

    /// Drains the stream at pass and context boundaries. No GPU wait.
    pub(crate) fn submit(&self) {
        let mut words = self.words.take();
        if !words.is_empty() {
            self.driver.execute(&words);
            words.clear();
        }
        self.words.set(words);
    }

    /// Uploads, reads and calls by a host must see all prior bindings
    /// and draws, including those earlier in the same pass.
    pub(crate) fn immediate(&self) -> &gl {
        self.submit();
        &self.raw
    }

    pub(crate) fn framebuffer(&self, id: FramebufferID) -> WebGlFramebuffer {
        self.driver.framebuffer(id.0.get())
    }

    commands! {
        1 enable(cap: u32);
        2 disable(cap: u32);
        3 use_program(id: Option<ProgramID>);
        4 bind_vertex_array(id: Option<VertexArrayID>);
        5 bind_framebuffer(target: u32, id: Option<FramebufferID>);
        6 bind_texture(target: u32, id: Option<TextureID>);
        7 active_texture(unit: u32);
        8 bind_sampler(unit: u32, id: Option<SamplerID>);
        9 bind_buffer_range(target: u32, index: u32, id: Option<BufferID>, offset: i32, size: i32);
        10 uniform_1_i32(location: Option<&UniformLocationID>, value: i32);
        11 draw_elements(mode: u32, count: i32, kind: u32, offset: i32);
        12 draw_elements_instanced(mode: u32, count: i32, kind: u32, offset: i32, instances: i32);

        13 depth_func(func: u32);
        14 depth_mask(write: bool);
        15 depth_range(near: f64, far: f64);
        16 stencil_op(fail: u32, depth_fail: u32, pass: u32);
        17 stencil_func(func: u32, reference: i32, mask: u32);
        18 stencil_mask(mask: u32);
        19 blend_color(r: f32, g: f32, b: f32, a: f32);
        20 blend_equation(equation: u32);
        21 blend_func(src: u32, dst: u32);
        22 color_mask(r: bool, g: bool, b: bool, a: bool);
        23 cull_face(face: u32);
        24 front_face(winding: u32);
        25 scissor(x: i32, y: i32, w: i32, h: i32);
        26 viewport(x: i32, y: i32, w: i32, h: i32);
        27 line_width(width: f32);
        28 pixel_store_i32(name: u32, value: i32);
        29 clear_color(r: f32, g: f32, b: f32, a: f32);
        30 clear_depth(depth: f64);
        31 clear_stencil(stencil: i32);
        32 clear(mask: u32);

        33 bind_buffer(target: u32, id: Option<BufferID>);
        34 buffer_data_size(target: u32, size: i32, usage: u32);
        35 enable_vertex_attrib_array(index: u32);
        36 vertex_attrib_pointer_f32(index: u32, size: i32, kind: u32, normalized: bool, stride: i32, offset: i32);
        37 vertex_attrib_divisor(index: u32, divisor: u32);
        38 framebuffer_texture_2d(target: u32, point: u32, face: u32, id: Option<TextureID>, level: i32);
        39 read_buffer(mode: u32);
        40 allocate_level(level: u32, internal: u32, w: u32, h: u32, format: u32, kind: u32);
        41 tex_parameter_i32(target: u32, name: u32, value: i32);
        42 generate_mipmap(target: u32);
        43 sampler_parameter_i32(id: SamplerID, name: u32, value: i32);
        44 sampler_parameter_f32(id: SamplerID, name: u32, value: f32);
        45 uniform_block_binding(id: ProgramID, index: u32, binding: u32);

        46 delete_buffer(id: BufferID);
        47 delete_texture(id: TextureID);
        48 delete_sampler(id: SamplerID);
        49 delete_vertex_array(id: VertexArrayID);
        50 delete_framebuffer(id: FramebufferID);
        51 delete_program(id: ProgramID);
        52 delete_shader(id: ShaderID);
    }

    fn record_slice(&self, command: &[u32], data: &[u32]) {
        let mut words = self.words.take();
        words.extend_from_slice(command);
        words.push(data.len() as u32);
        words.extend_from_slice(data);
        self.words.set(words);
    }

    pub(crate) unsafe fn draw_buffers(&self, buffers: &[u32]) {
        self.record_slice(&[53], buffers);
    }

    pub(crate) unsafe fn invalidate_framebuffer(&self, target: u32, attachments: &[u32]) {
        self.record_slice(&[54, target], attachments);
    }

    /// Keep per-draw uniform updates in order with the draws that use them.
    /// Borrow geometry and large uploads directly to avoid staging another
    /// copy. WebGL treats a zero element count as the rest of the array.
    pub(crate) unsafe fn buffer_sub_data_u8_slice(&self, target: u32, offset: i32, bytes: &[u8]) {
        if target == gl::UNIFORM_BUFFER
            && !bytes.is_empty()
            && bytes.len() <= 16 * 1024
            && let Ok(data) = bytemuck::try_cast_slice(bytes)
        {
            self.record_slice(&[55, offset as u32], data);
        } else {
            self.immediate().buffer_sub_data_with_i32_and_u8_array(target, offset, bytes);
        }
    }

    pub(crate) unsafe fn check_framebuffer_status(&self, target: u32) -> u32 {
        self.immediate().check_framebuffer_status(target)
    }

    pub(crate) unsafe fn get_error(&self) -> u32 {
        self.immediate().get_error()
    }

    pub(crate) unsafe fn finish(&self) {
        self.immediate().finish();
    }

    pub(crate) unsafe fn flush(&self) {
        self.immediate().flush();
    }

    pub(crate) fn extension(&self, name: &str) -> bool {
        self.raw.get_extension(name).ok().flatten().is_some()
    }

    pub(crate) unsafe fn get_parameter_i32(&self, name: u32) -> i32 {
        self.raw.get_parameter(name).ok().and_then(|v| v.as_f64()).unwrap_or_default() as i32
    }

    pub(crate) unsafe fn get_parameter_f32(&self, name: u32) -> f32 {
        self.raw.get_parameter(name).ok().and_then(|v| v.as_f64()).unwrap_or_default() as f32
    }

    pub(crate) unsafe fn get_parameter_string(&self, name: u32) -> String {
        self.raw.get_parameter(name).ok().and_then(|v| v.as_string()).unwrap_or_default()
    }

    pub(crate) unsafe fn get_parameter_f32_slice(&self, name: u32, values: &mut [f32]) {
        if let Ok(v) = self.raw.get_parameter(name)
            && let Some(array) = v.dyn_ref::<js_sys::Float32Array>()
            && array.length() as usize == values.len()
        {
            array.copy_to(values);
        }
    }

    pub(crate) unsafe fn create_shader(&self, stage: u32) -> Result<ShaderID, String> {
        NonZeroU32::new(self.driver.create(stage))
            .map(ShaderID)
            .ok_or_else(|| "WebGL2 failed to create a shader".to_owned())
    }

    pub(crate) unsafe fn shader_source(&self, shader: ShaderID, source: &str) {
        self.driver.source(shader.0.get(), source);
    }

    pub(crate) unsafe fn compile_shader(&self, shader: ShaderID) {
        self.driver.compile(shader.0.get());
    }

    pub(crate) unsafe fn get_shader_compile_status(&self, shader: ShaderID) -> bool {
        self.driver.compiled(shader.0.get())
    }

    pub(crate) unsafe fn get_shader_info_log(&self, shader: ShaderID) -> String {
        self.driver.shader_log(shader.0.get())
    }

    pub(crate) unsafe fn attach_shader(&self, program: ProgramID, shader: ShaderID) {
        self.driver.attach(program.0.get(), shader.0.get());
    }

    pub(crate) unsafe fn link_program(&self, program: ProgramID) {
        self.driver.link(program.0.get());
    }

    pub(crate) unsafe fn get_program_link_status(&self, program: ProgramID) -> bool {
        self.driver.parameter(program.0.get(), gl::LINK_STATUS) != 0
    }

    pub(crate) unsafe fn get_program_info_log(&self, program: ProgramID) -> String {
        self.driver.program_log(program.0.get())
    }

    pub(crate) unsafe fn get_program_parameter_i32(&self, program: ProgramID, name: u32) -> i32 {
        self.driver.parameter(program.0.get(), name)
    }

    pub(crate) unsafe fn get_active_uniform_block_name(&self, program: ProgramID, index: u32) -> String {
        self.driver.block_name(program.0.get(), index)
    }

    pub(crate) unsafe fn get_active_uniform_block_parameter_i32(
        &self,
        program: ProgramID,
        index: u32,
        name: u32,
    ) -> i32 {
        self.driver.block_parameter(program.0.get(), index, name)
    }

    pub(crate) unsafe fn get_uniform_location(&self, program: ProgramID, name: &str) -> Option<UniformLocationID> {
        NonZeroU32::new(self.driver.uniform(program.0.get(), name)).map(UniformLocationID)
    }

    pub(crate) unsafe fn get_attrib_location(&self, program: ProgramID, name: &str) -> Option<u32> {
        self.driver.attribute(program.0.get(), name).try_into().ok()
    }
}
