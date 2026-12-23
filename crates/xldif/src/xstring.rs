//! `ST_Xstring`, the escapes `SpreadsheetML` text may carry.

/// Decodes the `_xHHHH_` escapes OOXML uses for characters XML cannot carry
/// (ECMA-376 Part 1, `ST_Xstring`). `_x005F_` escapes a literal underscore, so
/// `_x005F_x000D_` stays the text `_x000D_`.
pub fn decode_xstring(text: &str) -> String {
    if !text.contains("_x") {
        return text.to_owned();
    }
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        if bytes[i] == b'_'
            && i + 7 <= text.len()
            && bytes[i + 1] == b'x'
            && bytes[i + 6] == b'_'
            && bytes[i + 2..i + 6].iter().all(u8::is_ascii_hexdigit)
        {
            let code = u32::from_str_radix(&text[i + 2..i + 6], 16).expect("four hex digits");
            if let Some(ch) = char::from_u32(code) {
                out.push(ch);
                i += 7;
                continue;
            }
        }
        let ch = text[i..].chars().next().expect("index on a char boundary");
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::decode_xstring;

    #[test]
    fn xstring_escapes_decode() {
        assert_eq!(decode_xstring("a_x000D_b"), "a\rb");
        assert_eq!(decode_xstring("_x005F_x000D_"), "_x000D_");
        assert_eq!(decode_xstring("plain_xyz_"), "plain_xyz_");
        assert_eq!(decode_xstring("한글_x0041_"), "한글A");
    }
}
