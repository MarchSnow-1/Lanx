//! 随机十六进制字符串
//! 随机源来自 getrandom，失败时返回 None 由调用方决定错误处理
//!
//! Random hexadecimal strings
//! The random source is getrandom; on failure it returns None and the caller decides the error handling

/// 生成指定字节数的随机十六进制字符串，随机源失败时返回 None
/// Generate a random hexadecimal string of the given byte count, returning None when the random source fails
pub fn random_hex(bytes: usize) -> Option<String> {
    let mut buffer = vec![0u8; bytes];
    getrandom::fill(&mut buffer).ok()?;
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes * 2);
    for byte in buffer {
        encoded.push(char::from(HEX[usize::from(byte >> 4)]));
        encoded.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    Some(encoded)
}

#[cfg(test)]
mod tests {
    use super::random_hex;

    #[test]
    fn generates_lowercase_hex_of_the_requested_size() {
        let encoded = random_hex(8).expect("random hexadecimal");
        assert_eq!(encoded.len(), 16);
        assert!(
            encoded
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        );
        assert_ne!(random_hex(8), random_hex(8));
        assert_eq!(random_hex(0).as_deref(), Some(""));
    }
}
