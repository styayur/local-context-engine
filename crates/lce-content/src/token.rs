//! Tokenization for content indexing and querying.
//!
//! Latin runs are split on word/case boundaries and lowercased so that
//! `getUserName` and `user_name` both match `username`. CJK runs are indexed
//! as character bigrams because word segmentation is unavailable offline; a
//! lone CJK character is emitted as a unigram.

/// FNV-1a 64-bit. Deterministic across runs and platforms; used for content
/// fingerprints, not for anything cryptographic.
#[must_use]
pub fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF)
}

/// Split `text` into index/query tokens. Empty input yields no tokens.
#[must_use]
pub fn tokenize(text: &str) -> Vec<String> {
    tokenize_with_limit(text, usize::MAX).unwrap_or_default()
}

/// Reject the whole document once it cannot fit. Keep scanning later, smaller
/// documents so that the catalog contains exactly the same authorized paths.
pub(crate) fn tokenize_with_limit(text: &str, limit: usize) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut iter = text.chars().peekable();

    while let Some(c) = iter.next() {
        if is_cjk(c) {
            if out.len() >= limit {
                return None;
            }
            let mut run = vec![c];
            while let Some(&next) = iter.peek() {
                if is_cjk(next) {
                    run.push(next);
                    iter.next();
                } else {
                    break;
                }
            }
            push_cjk(&run, &mut out);
        } else if c.is_alphanumeric() {
            if out.len() >= limit {
                return None;
            }
            let mut word = String::from(c);
            while let Some(&next) = iter.peek() {
                if next.is_alphanumeric() && !is_cjk(next) {
                    word.push(next);
                    iter.next();
                } else {
                    break;
                }
            }
            push_ident_parts(&word, &mut out);
        }
    }

    (out.len() <= limit).then_some(out)
}

fn push_cjk(run: &[char], out: &mut Vec<String>) {
    if run.len() == 1 {
        out.push(run[0].to_string());
        return;
    }
    for pair in run.windows(2) {
        out.push(pair.iter().collect());
    }
}

fn push_ident_parts(word: &str, out: &mut Vec<String>) {
    let mut part = String::new();
    let mut prev_lower = false;

    for c in word.chars() {
        if c == '_' {
            flush(&mut part, out);
            prev_lower = false;
        } else if c.is_ascii_uppercase() && prev_lower {
            flush(&mut part, out);
            part.push(c);
            prev_lower = false;
        } else {
            part.push(c);
            prev_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        }
    }
    flush(&mut part, out);
}

fn flush(part: &mut String, out: &mut Vec<String>) {
    if !part.is_empty() {
        out.push(part.to_lowercase());
        part.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_document_limit_matches_unbounded_tokenization() {
        for body in [
            "",
            "符号表!!!",
            "getUserName #",
            "a\n中b字 TestID",
            "C::foo_bar",
            "a ".repeat(200).as_str(),
        ] {
            let expected = tokenize(body);
            for limit in 0..=expected.len() + 1 {
                let actual = tokenize_with_limit(body, limit);
                assert_eq!(
                    actual.as_ref(),
                    (expected.len() <= limit).then_some(&expected)
                );
            }
        }
    }
    #[test]
    fn latin_words_are_lowercased_and_split() {
        let tokens = tokenize("getUserName and user_name");
        assert_eq!(tokens, ["get", "user", "name", "and", "user", "name"]);
    }

    #[test]
    fn cjk_is_bigrammed() {
        assert_eq!(tokenize("日志"), ["日志"]);
        assert_eq!(tokenize("日志文件"), ["日志", "志文", "文件"]);
        assert_eq!(tokenize("日"), ["日"]);
    }

    #[test]
    fn mixed_latin_and_cjk() {
        let tokens = tokenize("vscode日志");
        assert!(tokens.contains(&"vscode".to_string()));
        assert!(tokens.contains(&"日志".to_string()));
    }

    #[test]
    fn punctuation_is_skipped() {
        assert_eq!(tokenize("print(hello_world);"), ["print", "hello", "world"]);
    }

    #[test]
    fn fnv_is_stable_and_distinguishes_content() {
        assert_eq!(fnv1a64(b"hello"), fnv1a64(b"hello"));
        assert_ne!(fnv1a64(b"hello"), fnv1a64(b"world"));
        assert_eq!(fnv1a64("日志".as_bytes()), fnv1a64("日志".as_bytes()));
        assert_ne!(fnv1a64("日志".as_bytes()), fnv1a64("日志文件".as_bytes()));
    }
}
