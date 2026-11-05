//! Local link targets. Parsing is side-effect free; callers must check the
//! source endpoint before using a path on the client host.

use std::path::PathBuf;

pub(crate) fn path_target(target: &str) -> Option<PathBuf> {
    local_path(target).or_else(|| relative_path(target))
}

pub(crate) fn relative_path(target: &str) -> Option<PathBuf> {
    if target.starts_with(['/', '\\', '~'])
        || target.contains(':')
        || target.chars().any(char::is_control)
        || !target.contains('/')
    {
        return None;
    }
    let path = PathBuf::from(target);
    path.is_relative().then_some(path)
}

pub(crate) fn local_path(target: &str) -> Option<PathBuf> {
    let decoded;
    let path = if let Some(uri) = target.strip_prefix("file://") {
        let (authority, path) = uri.split_once('/')?;
        if !authority.is_empty() && !authority.eq_ignore_ascii_case("localhost") {
            return None;
        }
        if path.contains(['?', '#']) {
            return None;
        }
        decoded = decode_path(&format!("/{path}"))?;
        // File URLs spell Windows drive paths as /C:/..., independently of
        // the host parsing the URL. Path::is_absolute checks the native form.
        if decoded.as_bytes().get(2) == Some(&b':')
            && decoded
                .as_bytes()
                .get(1)
                .is_some_and(u8::is_ascii_alphabetic)
        {
            &decoded[1..]
        } else {
            &decoded
        }
    } else {
        target
    };
    if path.chars().any(char::is_control)
        || path.starts_with('\\')
        || path.starts_with("//")
        || path.starts_with("/\\")
    {
        return None;
    }
    let path = PathBuf::from(path);
    path.is_absolute().then_some(path)
}

fn decode_path(path: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(path.len());
    let mut input = path.bytes();
    while let Some(byte) = input.next() {
        bytes.push(if byte == b'%' {
            let high = char::from(input.next()?).to_digit(16)?;
            let low = char::from(input.next()?).to_digit(16)?;
            (high * 16 + low) as u8
        } else {
            byte
        });
    }
    String::from_utf8(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_targets_preserve_path_components_and_reject_schemes() {
        for target in [
            "temp/project-queue-20261030/dispatch.html",
            "./preview.html",
            "../preview.html",
            "temp/中文 preview.html",
            "temp/folder/",
        ] {
            assert_eq!(relative_path(target), Some(PathBuf::from(target)));
            assert_eq!(path_target(target), Some(PathBuf::from(target)));
        }
        for target in [
            "",
            "preview.html",
            "~/preview.html",
            "//host/share",
            "\\\\host\\share",
            "https://example.com/a",
            "file:relative/path",
            "javascript:alert(1)/x",
            "temp/a\nfile",
        ] {
            assert!(relative_path(target).is_none(), "must reject {target:?}");
        }
    }

    #[test]
    fn local_file_urls_decode_once_and_keep_literal_path_characters() {
        let native = std::env::current_dir().unwrap().join("中文 a+b%20.html");
        let native = native.to_str().unwrap();
        let uri_path = native.replace('\\', "/");
        let uri_path = if uri_path.starts_with('/') {
            uri_path
        } else {
            format!("/{uri_path}")
        };
        let encoded = uri_path.replace('%', "%25").replace(' ', "%20");
        for authority in ["", "localhost", "LOCALHOST"] {
            assert_eq!(
                local_path(&format!("file://{authority}{encoded}")),
                Some(PathBuf::from(native))
            );
        }
        assert_eq!(local_path(native), Some(PathBuf::from(native)));
    }

    #[test]
    fn local_file_targets_reject_remote_relative_and_malformed_urls() {
        for target in [
            "file://server/share/file",
            "file://user@localhost/tmp/file",
            "file://localhost:80/tmp/file",
            "file:relative",
            "file:///tmp/%",
            "file:///tmp/%GG",
            "file:///tmp/%FF",
            "file:///tmp/%00",
            "file:///tmp/%0A",
            "file:////server/share",
            "file:///%5Cserver/share",
            "file:///tmp/a?query",
            "file:///tmp/a#fragment",
            "//server/share",
            "/\\server/share",
            "\\\\server\\share",
            "./preview.html",
            "../preview.html",
            "~/preview.html",
            "preview.html",
            "javascript:alert(1)",
            "data:text/html,hello",
            "https://example.com",
        ] {
            assert!(local_path(target).is_none(), "must reject {target:?}");
        }
    }
}
