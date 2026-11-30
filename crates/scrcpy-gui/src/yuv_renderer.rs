use std::sync::{Arc, Mutex};

use eframe::glow::{self, HasContext};
use scrcpy_media::VideoFrame;

const VERT_SRC: &str = r#"#version 330 core
out vec2 v_uv;
void main() {
    vec2 pos = vec2(
        (gl_VertexID == 1 || gl_VertexID == 3) ? 1.0 : -1.0,
        (gl_VertexID >= 2) ? 1.0 : -1.0
    );
    v_uv = vec2(
        (pos.x + 1.0) * 0.5,
        (1.0 - pos.y) * 0.5
    );
    gl_Position = vec4(pos, 0.0, 1.0);
}
"#;

const FRAG_SRC: &str = r#"#version 330 core
in vec2 v_uv;
out vec4 frag_color;

uniform sampler2D u_tex_y;
uniform sampler2D u_tex_u;
uniform sampler2D u_tex_v;

void main() {
    float y = texture(u_tex_y, v_uv).r - 0.0627451;
    float u = texture(u_tex_u, v_uv).r - 0.5019608;
    float v = texture(u_tex_v, v_uv).r - 0.5019608;

    float r = 1.164383 * y + 1.596027 * v;
    float g = 1.164383 * y - 0.391762 * u - 0.812968 * v;
    float b = 1.164383 * y + 2.017232 * u;

    frag_color = vec4(clamp(vec3(r, g, b), 0.0, 1.0), 1.0);
}
"#;

struct GlResources {
    program: glow::Program,
    vao: glow::VertexArray,
    tex_y: glow::Texture,
    tex_u: glow::Texture,
    tex_v: glow::Texture,
    loc_y: glow::UniformLocation,
    loc_u: glow::UniformLocation,
    loc_v: glow::UniformLocation,
    tex_size: (u32, u32),
}

/// GPU-accelerated YUV420P -> RGB renderer using `glow` (OpenGL 3.3).
pub struct YuvGlRenderer {
    resources: Option<GlResources>,
    pending_frame: Option<VideoFrame>,
    has_uploaded: bool,
}

impl YuvGlRenderer {
    pub fn new_shared() -> Arc<Mutex<Self>> {
        Arc::new(Mutex::new(Self {
            resources: None,
            pending_frame: None,
            has_uploaded: false,
        }))
    }

    pub fn queue_frame(&mut self, frame: VideoFrame) {
        self.pending_frame = Some(frame);
    }

    pub fn has_frame(&self) -> bool {
        self.has_uploaded || self.pending_frame.is_some()
    }

    pub fn paint(&mut self, gl: &glow::Context, viewport: (i32, i32, i32, i32)) {
        if self.resources.is_none() {
            match unsafe { init_gl(gl) } {
                Ok(res) => self.resources = Some(res),
                Err(e) => {
                    tracing::error!(error = %e, "failed to initialize YUV GL shader");
                    return;
                }
            }
        }

        let Some(res) = &mut self.resources else {
            return;
        };

        if let Some(frame) = self.pending_frame.take() {
            unsafe { upload_frame(gl, res, &frame) };
            self.has_uploaded = true;
        }

        if !self.has_uploaded {
            return;
        }

        unsafe {
            gl.viewport(viewport.0, viewport.1, viewport.2, viewport.3);
            gl.use_program(Some(res.program));
            gl.bind_vertex_array(Some(res.vao));

            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(res.tex_y));
            gl.uniform_1_i32(Some(&res.loc_y), 0);

            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_2D, Some(res.tex_u));
            gl.uniform_1_i32(Some(&res.loc_u), 1);

            gl.active_texture(glow::TEXTURE2);
            gl.bind_texture(glow::TEXTURE_2D, Some(res.tex_v));
            gl.uniform_1_i32(Some(&res.loc_v), 2);

            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);

            gl.active_texture(glow::TEXTURE0);
            gl.bind_vertex_array(None);
            gl.use_program(None);
        }
    }

    pub fn destroy(&mut self, gl: &glow::Context) {
        if let Some(res) = self.resources.take() {
            unsafe {
                gl.delete_texture(res.tex_y);
                gl.delete_texture(res.tex_u);
                gl.delete_texture(res.tex_v);
                gl.delete_vertex_array(res.vao);
                gl.delete_program(res.program);
            }
        }
    }
}

unsafe fn compile_shader(
    gl: &glow::Context,
    shader_type: u32,
    src: &str,
) -> Result<glow::Shader, String> {
    let shader = gl.create_shader(shader_type)?;
    gl.shader_source(shader, src);
    gl.compile_shader(shader);
    if !gl.get_shader_compile_status(shader) {
        let log = gl.get_shader_info_log(shader);
        gl.delete_shader(shader);
        return Err(log);
    }
    Ok(shader)
}

unsafe fn create_plane_texture(gl: &glow::Context) -> Result<glow::Texture, String> {
    let tex = gl.create_texture()?;
    gl.bind_texture(glow::TEXTURE_2D, Some(tex));
    gl.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_MIN_FILTER,
        glow::LINEAR as i32,
    );
    gl.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_MAG_FILTER,
        glow::LINEAR as i32,
    );
    gl.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_WRAP_S,
        glow::CLAMP_TO_EDGE as i32,
    );
    gl.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_WRAP_T,
        glow::CLAMP_TO_EDGE as i32,
    );
    Ok(tex)
}

unsafe fn init_gl(gl: &glow::Context) -> Result<GlResources, String> {
    let vs = compile_shader(gl, glow::VERTEX_SHADER, VERT_SRC)?;
    let fs = compile_shader(gl, glow::FRAGMENT_SHADER, FRAG_SRC)?;
    let program = gl.create_program()?;
    gl.attach_shader(program, vs);
    gl.attach_shader(program, fs);
    gl.link_program(program);
    gl.delete_shader(vs);
    gl.delete_shader(fs);
    if !gl.get_program_link_status(program) {
        let log = gl.get_program_info_log(program);
        gl.delete_program(program);
        return Err(log);
    }

    let vao = gl.create_vertex_array()?;
    let tex_y = create_plane_texture(gl)?;
    let tex_u = create_plane_texture(gl)?;
    let tex_v = create_plane_texture(gl)?;

    let loc_y = gl
        .get_uniform_location(program, "u_tex_y")
        .ok_or("missing u_tex_y")?;
    let loc_u = gl
        .get_uniform_location(program, "u_tex_u")
        .ok_or("missing u_tex_u")?;
    let loc_v = gl
        .get_uniform_location(program, "u_tex_v")
        .ok_or("missing u_tex_v")?;

    Ok(GlResources {
        program,
        vao,
        tex_y,
        tex_u,
        tex_v,
        loc_y,
        loc_u,
        loc_v,
        tex_size: (0, 0),
    })
}

unsafe fn upload_plane(
    gl: &glow::Context,
    tex: glow::Texture,
    w: i32,
    h: i32,
    stride: i32,
    data: &[u8],
    realloc: bool,
) {
    gl.bind_texture(glow::TEXTURE_2D, Some(tex));
    gl.pixel_store_i32(glow::UNPACK_ROW_LENGTH, stride);
    if realloc {
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            glow::R8 as i32,
            w,
            h,
            0,
            glow::RED,
            glow::UNSIGNED_BYTE,
            Some(data),
        );
    } else {
        gl.tex_sub_image_2d(
            glow::TEXTURE_2D,
            0,
            0,
            0,
            w,
            h,
            glow::RED,
            glow::UNSIGNED_BYTE,
            glow::PixelUnpackData::Slice(data),
        );
    }
}

unsafe fn upload_frame(gl: &glow::Context, res: &mut GlResources, frame: &VideoFrame) {
    let w = frame.width as i32;
    let h = frame.height as i32;
    if w <= 0 || h <= 0 {
        return;
    }
    let realloc = res.tex_size != (frame.width, frame.height);
    res.tex_size = (frame.width, frame.height);

    gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);

    upload_plane(gl, res.tex_y, w, h, frame.y_stride as i32, &frame.y, realloc);
    upload_plane(
        gl,
        res.tex_u,
        w / 2,
        h / 2,
        frame.u_stride as i32,
        &frame.u,
        realloc,
    );
    upload_plane(
        gl,
        res.tex_v,
        w / 2,
        h / 2,
        frame.v_stride as i32,
        &frame.v,
        realloc,
    );

    gl.pixel_store_i32(glow::UNPACK_ROW_LENGTH, 0);
    gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
}
