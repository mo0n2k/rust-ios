/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Programmable pipeline calls for EAGL API 2. Only these contexts are
//! guaranteed to have the desktop dispatch table loaded and current.
use super::*;
use crate::gles::gles1_on_gl2::glsl;

fn with_es2<R: Default>(env: &mut Environment, f: impl FnOnce(&mut dyn GLES, &mut Mem) -> R) -> R {
    if !super::super::eagl::current_is_es2(env) {
        return R::default();
    }
    with_ctx_and_mem(env, f)
}

macro_rules! scalar {
    ($guest:ident, $host:ident ($($arg:ident: $ty:ty),*) $(-> $result:ty)?) => {
        pub(super) fn $guest(env: &mut Environment, $($arg: $ty),*) $(-> $result)? {
            with_es2(env, |_, _| unsafe { gl::$host($($arg),*) })
        }
    };
}

scalar!(glCreateShader, CreateShader(kind: GLenum) -> GLuint);
scalar!(glCompileShader, CompileShader(shader: GLuint));
scalar!(glDeleteShader, DeleteShader(shader: GLuint));
scalar!(glIsShader, IsShader(shader: GLuint) -> GLboolean);
scalar!(glCreateProgram, CreateProgram() -> GLuint);
scalar!(
    glAttachShader,
    AttachShader(program: GLuint, shader: GLuint)
);
scalar!(
    glDetachShader,
    DetachShader(program: GLuint, shader: GLuint)
);
scalar!(glLinkProgram, LinkProgram(program: GLuint));
scalar!(glUseProgram, UseProgram(program: GLuint));
scalar!(glValidateProgram, ValidateProgram(program: GLuint));
scalar!(glDeleteProgram, DeleteProgram(program: GLuint));
scalar!(glIsProgram, IsProgram(program: GLuint) -> GLboolean);

pub(super) fn glShaderSource(
    env: &mut Environment,
    shader: GLuint,
    count: GLsizei,
    strings: ConstPtr<ConstPtr<u8>>,
    lengths: ConstPtr<GLint>,
) {
    with_es2(env, |_, mem| {
        if count <= 0 {
            unsafe { gl::ShaderSource(shader, count, std::ptr::null(), std::ptr::null()) };
            return;
        }
        // Pointers are 32-bit guest addresses. A token can span multiple
        // strings, so concatenate without separators before translation.
        let mut source = Vec::new();
        for i in 0..count as GuestUSize {
            let ptr = mem.read(strings + i);
            let len = if lengths.is_null() {
                -1
            } else {
                mem.read(lengths + i)
            };
            source.extend_from_slice(if len < 0 {
                mem.cstr_at(ptr)
            } else {
                mem.bytes_at(ptr, len as GuestUSize)
            });
        }
        let translated = glsl::translate(&source);
        let len = GLint::try_from(translated.len()).unwrap();
        unsafe { gl::ShaderSource(shader, 1, &translated.as_ptr().cast(), &len) };
    });
}

macro_rules! object_queries {
    ($query:ident, $get:ident, $log:ident, $get_log:ident) => {
        pub(super) fn $query(
            env: &mut Environment,
            object: GLuint,
            pname: GLenum,
            out: MutPtr<GLint>,
        ) {
            with_es2(env, |_, mem| unsafe {
                gl::$get(object, pname, mem.ptr_at_mut(out, 1))
            })
        }

        pub(super) fn $log(
            env: &mut Environment,
            object: GLuint,
            capacity: GLsizei,
            length: MutPtr<GLsizei>,
            log: MutPtr<u8>,
        ) {
            with_es2(env, |_, mem| {
                let length = if length.is_null() {
                    std::ptr::null_mut()
                } else {
                    mem.ptr_at_mut(length, 1)
                };
                let log = if capacity <= 0 {
                    std::ptr::null_mut()
                } else {
                    mem.ptr_at_mut(log, capacity as GuestUSize).cast()
                };
                unsafe { gl::$get_log(object, capacity, length, log) };
            })
        }
    };
}
object_queries!(
    glGetShaderiv,
    GetShaderiv,
    glGetShaderInfoLog,
    GetShaderInfoLog
);
object_queries!(
    glGetProgramiv,
    GetProgramiv,
    glGetProgramInfoLog,
    GetProgramInfoLog
);

fn name_ptr(mem: &Mem, name: ConstPtr<u8>) -> *const gl::types::GLchar {
    let len = mem.cstr_at(name).len() as GuestUSize;
    mem.ptr_at(name, len + 1).cast()
}

pub(super) fn glGetUniformLocation(
    env: &mut Environment,
    program: GLuint,
    name: ConstPtr<u8>,
) -> GLint {
    with_es2(env, |_, mem| unsafe {
        gl::GetUniformLocation(program, name_ptr(mem, name))
    })
}
pub(super) fn glGetAttribLocation(
    env: &mut Environment,
    program: GLuint,
    name: ConstPtr<u8>,
) -> GLint {
    with_es2(env, |_, mem| unsafe {
        gl::GetAttribLocation(program, name_ptr(mem, name))
    })
}
pub(super) fn glBindAttribLocation(
    env: &mut Environment,
    program: GLuint,
    index: GLuint,
    name: ConstPtr<u8>,
) {
    with_es2(env, |_, mem| unsafe {
        gl::BindAttribLocation(program, index, name_ptr(mem, name))
    })
}

scalar!(glUniform1i, Uniform1i(loc: GLint, x: GLint));
scalar!(glUniform2i, Uniform2i(loc: GLint, x: GLint, y: GLint));
scalar!(
    glUniform3i,
    Uniform3i(loc: GLint, x: GLint, y: GLint, z: GLint)
);
scalar!(
    glUniform4i,
    Uniform4i(loc: GLint, x: GLint, y: GLint, z: GLint, w: GLint)
);
scalar!(glUniform1f, Uniform1f(loc: GLint, x: GLfloat));
scalar!(glUniform2f, Uniform2f(loc: GLint, x: GLfloat, y: GLfloat));
scalar!(
    glUniform3f,
    Uniform3f(loc: GLint, x: GLfloat, y: GLfloat, z: GLfloat)
);
scalar!(
    glUniform4f,
    Uniform4f(loc: GLint, x: GLfloat, y: GLfloat, z: GLfloat, w: GLfloat)
);

macro_rules! uniform_array {
    ($guest:ident, $host:ident, $ty:ty, $width:literal $(, $transpose:ident)?) => {
        pub(super) fn $guest(env: &mut Environment, loc: GLint, count: GLsizei, $($transpose: GLboolean,)? values: ConstPtr<$ty>) {
            with_es2(env, |_, mem| {
                let ptr = if count <= 0 || loc == -1 {
                    std::ptr::null()
                } else {
                    let n = (count as GuestUSize).checked_mul($width).unwrap();
                    mem.ptr_at(values, n)
                };
                unsafe { gl::$host(loc, count, $($transpose,)? ptr) }
            })
        }
    };
}
uniform_array!(glUniform1iv, Uniform1iv, GLint, 1);
uniform_array!(glUniform2iv, Uniform2iv, GLint, 2);
uniform_array!(glUniform3iv, Uniform3iv, GLint, 3);
uniform_array!(glUniform4iv, Uniform4iv, GLint, 4);
uniform_array!(glUniform1fv, Uniform1fv, GLfloat, 1);
uniform_array!(glUniform2fv, Uniform2fv, GLfloat, 2);
uniform_array!(glUniform3fv, Uniform3fv, GLfloat, 3);
uniform_array!(glUniform4fv, Uniform4fv, GLfloat, 4);
uniform_array!(glUniformMatrix2fv, UniformMatrix2fv, GLfloat, 4, transpose);
uniform_array!(glUniformMatrix3fv, UniformMatrix3fv, GLfloat, 9, transpose);
uniform_array!(glUniformMatrix4fv, UniformMatrix4fv, GLfloat, 16, transpose);

scalar!(
    glEnableVertexAttribArray,
    EnableVertexAttribArray(index: GLuint)
);
scalar!(
    glDisableVertexAttribArray,
    DisableVertexAttribArray(index: GLuint)
);
scalar!(glVertexAttrib1f, VertexAttrib1f(index: GLuint, x: GLfloat));
scalar!(
    glVertexAttrib2f,
    VertexAttrib2f(index: GLuint, x: GLfloat, y: GLfloat)
);
scalar!(
    glVertexAttrib3f,
    VertexAttrib3f(index: GLuint, x: GLfloat, y: GLfloat, z: GLfloat)
);
scalar!(
    glVertexAttrib4f,
    VertexAttrib4f(index: GLuint, x: GLfloat, y: GLfloat, z: GLfloat, w: GLfloat)
);

pub(super) fn glVertexAttribPointer(
    env: &mut Environment,
    index: GLuint,
    size: GLint,
    kind: GLenum,
    normalized: GLboolean,
    stride: GLsizei,
    pointer: ConstVoidPtr,
) {
    with_es2(env, |gles, mem| unsafe {
        let ptr = translate_pointer_or_offset_to_host(gles, mem, pointer, gl::ARRAY_BUFFER_BINDING);
        gl::VertexAttribPointer(index, size, kind, normalized, stride, ptr)
    })
}
