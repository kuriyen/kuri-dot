//! What a message says: a list of blocks, not a text with marks in it, so
//! nothing a person types can turn into a mention or a link by itself.

use serde::{Deserialize, Serialize};

use crate::fault::{Code, Fault};
use crate::id::Dot;

/// The most blocks in one message.
pub const MAX_BLOCKS: usize = 100;

/// The most bytes of one message's blocks, written as JSON. Counted as
/// written and not as typed, since a character may take six there, and a
/// log's entry has a limit of its own that a message must always fit.
pub const MAX_BYTES: usize = 150_000;

/// One piece of a message. A client that meets a type it does not know
/// shows that there is something it cannot show.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Block {
    /// Plain text. Nothing in it is marking.
    Text { text: String },
    /// Code, a log, a command's output: shown as it is, in fixed width.
    Code {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        language: Option<String>,
        text: String,
    },
    /// Calls one dot, who is in the conversation.
    Mention { dot: Dot },
    /// Calls everyone in the conversation.
    MentionAll {},
    /// A link, shown as `text` or, without it, as itself.
    Link {
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
}

/// Refuses blocks that break a rule. That a mentioned dot is in the
/// conversation is the conversation's to check.
pub fn check(blocks: &[Block]) -> Result<(), Fault> {
    let bad = |why: String| Err(Fault::new(Code::BadContent, why));
    if blocks.len() > MAX_BLOCKS {
        return bad(format!("{} blocks, over {MAX_BLOCKS}", blocks.len()));
    }
    let blank = |b: &Block| matches!(b, Block::Text { text } | Block::Code { text, .. } if text.trim().is_empty());
    if blocks.iter().all(blank) {
        return bad("the message says nothing".into());
    }
    for block in blocks {
        match block {
            Block::Link { url, .. } if !is_web(url) => {
                return bad(format!(
                    "{url:?} is not a link: http, https or mailto, no spaces"
                ));
            }
            Block::Code {
                language: Some(language),
                ..
            } if language.is_empty()
                || language.len() > 32
                || language
                    .chars()
                    .any(|c| c.is_control() || c.is_whitespace()) =>
            {
                return bad(format!("{language:?} is not a language's name"));
            }
            _ => {}
        }
    }
    let bytes = serde_json::to_vec(blocks).expect("blocks serialize").len();
    if bytes > MAX_BYTES {
        return bad(format!("{bytes} bytes, over {MAX_BYTES}"));
    }
    Ok(())
}

/// The most bytes of a reaction. One emoji may be made of many characters:
/// a family of four with skin tones is 41 bytes.
pub const MAX_EMOJI: usize = 64;

/// Refuses a reaction that is not one thing to show. Whether it is an emoji
/// is not asked: there are new ones every year, and a client that cannot
/// draw one shows it as text.
pub fn check_emoji(emoji: &str) -> Result<(), Fault> {
    let odd = |c: char| c.is_control() || c.is_whitespace();
    if emoji.is_empty() || emoji.len() > MAX_EMOJI || emoji.chars().any(odd) {
        return Err(Fault::new(
            Code::BadContent,
            format!("{emoji:?} is not a reaction: 1 to {MAX_EMOJI} bytes, no spaces"),
        ));
    }
    Ok(())
}

/// A link opens where the reader is, so only the kinds that open a page or
/// a letter are let through: never `javascript:`, `file:` or an app's own.
fn is_web(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once(':') else {
        return false;
    };
    let rest = match scheme.to_ascii_lowercase().as_str() {
        "http" | "https" => rest.strip_prefix("//").unwrap_or(""),
        "mailto" => rest,
        _ => "",
    };
    !rest.is_empty() && !url.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// Whom the blocks call.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mentions {
    /// The dots called by name, each once, in order.
    pub dots: Vec<Dot>,
    /// Whether everyone is called.
    pub all: bool,
}

impl Mentions {
    pub fn of(blocks: &[Block]) -> Mentions {
        let mut mentions = Mentions::default();
        for block in blocks {
            match block {
                Block::Mention { dot } if !mentions.dots.contains(dot) => {
                    mentions.dots.push(dot.clone());
                }
                Block::MentionAll {} => mentions.all = true,
                _ => {}
            }
        }
        mentions
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Block {
        Block::Text { text: s.into() }
    }

    fn link(url: &str) -> Block {
        Block::Link {
            url: url.into(),
            text: None,
        }
    }

    #[test]
    fn a_message_says_something() {
        assert!(check(&[]).is_err());
        assert!(check(&[text(" \n")]).is_err());
        check(&[text(" "), text("hi")]).unwrap();
        check(&[Block::MentionAll {}]).unwrap();
    }

    #[test]
    fn links_open_pages_and_letters_only() {
        for good in [
            "https://a.example/x?y#z",
            "HTTP://a.example",
            "mailto:a@b.example",
        ] {
            check(&[link(good)]).unwrap();
        }
        for bad in [
            "javascript:alert(1)",
            "file:///etc/passwd",
            "https:",
            "https://",
            "http:a",
            "https://a b",
            " https://a.example",
            "a.example",
            "",
        ] {
            assert_eq!(
                check(&[link(bad)]).unwrap_err().code,
                Code::BadContent,
                "{bad:?}"
            );
        }
    }

    #[test]
    fn a_reaction_is_one_thing() {
        for good in ["👍", "👩🏽‍👩🏽‍👧🏽‍👦🏽", "❤️", "+1"] {
            check_emoji(good).unwrap();
        }
        for bad in ["", " ", "👍 👍", "a\n", &"👍".repeat(17)] {
            assert!(check_emoji(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn size_is_counted_as_written() {
        check(&[text(&"a".repeat(MAX_BYTES - 100))]).unwrap();
        // Each of these is one byte typed and six written.
        assert!(check(&[text(&"\u{1}".repeat(MAX_BYTES / 6))]).is_err());
        check(&vec![text("a"); MAX_BLOCKS]).unwrap();
        assert!(check(&vec![text("a"); MAX_BLOCKS + 1]).is_err());
    }

    #[test]
    fn mentions_are_each_once() {
        let ana: Dot = "ana".parse().unwrap();
        let at = Block::Mention { dot: ana.clone() };
        assert_eq!(
            Mentions::of(&[at.clone(), text("and"), at, Block::MentionAll {}]),
            Mentions {
                dots: vec![ana],
                all: true
            }
        );
    }

    #[test]
    fn blocks_on_the_wire() {
        let blocks = [
            text("hi"),
            Block::Mention {
                dot: "ana".parse().unwrap(),
            },
            Block::MentionAll {},
            Block::Code {
                language: None,
                text: "ls".into(),
            },
        ];
        let json = r#"[{"type":"text","text":"hi"},{"type":"mention","dot":"ana"},{"type":"mention_all"},{"type":"code","text":"ls"}]"#;
        assert_eq!(serde_json::to_string(&blocks).unwrap(), json);
        assert_eq!(serde_json::from_str::<Vec<Block>>(json).unwrap(), blocks);
        assert!(serde_json::from_str::<Block>(r#"{"type":"video"}"#).is_err());
    }
}
