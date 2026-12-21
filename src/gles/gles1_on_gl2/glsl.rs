/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! GLSL ES 1.00 subset for the desktop 2.1 compatibility context.
//! GLSL 1.20 already has the legacy interface, texture functions and outputs.
//! Leave preprocessing (including the non-GL_ES branch) to the driver.

pub(crate) fn translate(source: &[u8]) -> Vec<u8> {
    let mut out = b"#version 120\n#line 1\n".to_vec();
    let start = out.len();
    out.extend_from_slice(source);
    let body = &mut out[start..];
    // Blank comments first so they act as whitespace even inside directives.
    let mut i = 0;
    while i < body.len() {
        let end = if body[i..].starts_with(b"//") {
            i + body[i..]
                .iter()
                .position(|&b| matches!(b, b'\r' | b'\n'))
                .unwrap_or(body.len() - i)
        } else if body[i..].starts_with(b"/*") {
            let Some(n) = body[i + 2..].windows(2).position(|s| s == b"*/") else {
                break; // Let the driver diagnose the unterminated comment.
            };
            i + 4 + n
        } else {
            i += 1;
            continue;
        };
        blank(&mut body[i..end]);
        i = end;
    }
    // Only replace a leading ES 1.00 directive. Other versions should fail.
    if let Some(i) = body.iter().position(|b| !b.is_ascii_whitespace()) {
        if body[i] == b'#' {
            let line = body[i + 1..]
                .split_mut(|&b| matches!(b, b'\r' | b'\n'))
                .next()
                .unwrap();
            let mut words = line
                .split(u8::is_ascii_whitespace)
                .filter(|s| !s.is_empty());
            if words.next() == Some(b"version")
                && words.next() == Some(b"100")
                && words.next().is_none()
            {
                line.fill(b' ');
                body[i] = b' ';
            }
        }
    }
    i = 0;
    while i < body.len() {
        let begin = i;
        while i < body.len() && (body[i].is_ascii_alphanumeric() || body[i] == b'_') {
            i += 1;
        }
        if begin == i {
            i += 1;
            continue;
        }
        match &body[begin..i] {
            b"precision" => {
                if let Some(n) = body[i..].iter().position(|&b| b == b';') {
                    i += n + 1;
                    blank(&mut body[begin..i]);
                }
            }
            b"lowp" | b"mediump" | b"highp" => blank(&mut body[begin..i]),
            _ => {}
        }
    }
    out
}

fn blank(bytes: &mut [u8]) {
    for b in bytes {
        if !matches!(*b, b'\n' | b'\r') {
            *b = b' ';
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vertex_interface() {
        let shader = b"attribute highp vec4 pos; varying lowp vec2 uv;\nvoid main(){gl_Position=pos;gl_PointSize=1.0;}";
        let result = String::from_utf8(translate(shader)).unwrap();
        assert_eq!(result.split_whitespace().collect::<Vec<_>>().join(" "),
            "#version 120 #line 1 attribute vec4 pos; varying vec2 uv; void main(){gl_Position=pos;gl_PointSize=1.0;}");
    }

    #[test]
    fn fragment_and_directives() {
        let shader = b"/* comment */ # version 100 // es\r\n#ifdef GL_ES\nprecision /* ; */ mediump\nfloat;\n#endif\nuniform lowp sampler2D tex;\nvoid main(){gl_FragColor=texture2D(tex,gl_FragCoord.xy);}";
        let result = String::from_utf8(translate(shader)).unwrap();
        assert_eq!(result.matches("version").count(), 1);
        assert_eq!(result.lines().count(), 9);
        assert!(result.contains("#ifdef GL_ES"));
        assert!(!result.contains("float"));
        assert!(result.ends_with("gl_FragColor=texture2D(tex,gl_FragCoord.xy);}"));
    }

    #[test]
    fn comments_and_identifier_boundaries() {
        let shader = b"// precision highp\n#define P mediump\nP float highpass, lowp_2, myprecision; /* highp */";
        let result = String::from_utf8(translate(shader)).unwrap();
        assert!(result.contains("P float highpass, lowp_2, myprecision;"));
        assert!(!result.contains("mediump"));
    }

    #[test]
    fn unsupported_version_is_not_silently_downgraded() {
        assert!(translate(b"#version 300 es").ends_with(b"#version 300 es"));
    }
}
