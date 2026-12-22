//! What a message says: a list of blocks, not a text with marks in it, so
//! nothing a person types can turn into a mention or a link by itself.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::fault::{Code, Fault};
use crate::id::{Dot, FileId};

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
    /// A file, whose bytes were sent to the conversation before.
    File {
        file: FileId,
        /// How many bytes it has.
        size: u64,
        /// What it was called where it came from. A name and never a path,
        /// and nothing hidden in it that would make it read as another.
        name: String,
        /// What the sender says it is: `image/jpeg`, or
        /// `application/octet-stream` if they cannot tell. A client goes by
        /// it to choose how to show the file, and never runs it for it.
        media: String,
        /// For a picture or a film: how to show it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        picture: Option<Picture>,
    },
}

/// What is known of a picture before its bytes are there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Picture {
    /// Its size in pixels, the way up it is shown, so that its place can be
    /// kept.
    pub width: u32,
    pub height: u32,
    /// A small picture of it to show first, for whoever is on a slow line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<Bytes>,
}

/// Bytes that were sent to a conversation.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bytes {
    pub file: FileId,
    pub size: u64,
}

/// The most bytes of one file.
pub const MAX_FILE: u64 = 1 << 30;

/// The most bytes of a preview.
pub const MAX_PREVIEW: u64 = 256 * 1024;

/// The longest name of a file, in bytes: what a disk takes.
pub const MAX_FILE_NAME: usize = 255;

/// The longest side of a picture, in pixels.
pub const MAX_SIDE: u32 = 100_000;

/// All the files the blocks name, previews among them, each once.
pub fn files(blocks: &[Block]) -> BTreeSet<Bytes> {
    let mut files = BTreeSet::new();
    for block in blocks {
        if let Block::File {
            file,
            size,
            picture,
            ..
        } = block
        {
            files.insert(Bytes {
                file: file.clone(),
                size: *size,
            });
            files.extend(picture.iter().filter_map(|p| p.preview.clone()));
        }
    }
    files
}

fn check_file(name: &str, media: &str, picture: Option<&Picture>) -> Result<(), String> {
    // Those that turn the direction of what follows: with one, a program
    // can be made to read as a picture.
    let turns = |c: char| matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    let odd = |c: char| c.is_control() || c == '/' || c == '\\' || turns(c);
    if name.trim().is_empty()
        || name.len() > MAX_FILE_NAME
        || matches!(name, "." | "..")
        || name.chars().any(odd)
    {
        return Err(format!("{name:?} is not a file's name"));
    }
    let word = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"!#$&^_.+-".contains(&b))
    };
    let known = media.split_once('/');
    if media.len() > 100 || !known.is_some_and(|(kind, of)| word(kind) && word(of)) {
        return Err(format!("{media:?} is not a media type"));
    }
    if let Some(Picture {
        width,
        height,
        preview,
    }) = picture
    {
        let fits = 1..=MAX_SIDE;
        if !fits.contains(width) || !fits.contains(height) {
            return Err(format!("{width} by {height} is no picture's size"));
        }
        if preview.as_ref().is_some_and(|p| p.size > MAX_PREVIEW) {
            return Err(format!("the preview is over {MAX_PREVIEW} bytes"));
        }
    }
    Ok(())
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
            Block::File {
                name,
                media,
                picture,
                ..
            } => {
                if let Err(why) = check_file(name, media, picture.as_ref()) {
                    return bad(why);
                }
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

    fn file(name: &str, media: &str, picture: Option<Picture>) -> Block {
        Block::File {
            file: "0".repeat(64).parse().unwrap(),
            size: 3,
            name: name.into(),
            media: media.into(),
            picture,
        }
    }

    #[test]
    fn a_file_alone_says_something_and_has_a_name() {
        for good in ["a", "週末 爬山.jpg", ".profile", "a..b", &"a".repeat(255)] {
            check(&[file(good, "image/jpeg", None)]).unwrap();
        }
        for bad in [
            "",
            " ",
            ".",
            "..",
            "a/b",
            "..\\b",
            "a\nb",
            "photo\u{202e}gpj.exe",
            &"a".repeat(256),
        ] {
            let refused = check(&[file(bad, "image/jpeg", None)]).unwrap_err();
            assert_eq!(refused.code, Code::BadContent, "{bad:?}");
        }
    }

    #[test]
    fn a_file_is_of_one_type() {
        for good in ["application/octet-stream", "image/svg+xml", "x/y"] {
            check(&[file("a", good, None)]).unwrap();
        }
        for bad in [
            "",
            "image",
            "image/",
            "/a",
            "a/b/c",
            "Image/PNG",
            "a/b; c=d",
        ] {
            assert!(check(&[file("a", bad, None)]).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_picture_has_a_size_and_a_small_preview() {
        let picture = |width, height, size| {
            let preview = Some(Bytes {
                file: "1".repeat(64).parse().unwrap(),
                size,
            });
            file(
                "a",
                "image/png",
                Some(Picture {
                    width,
                    height,
                    preview,
                }),
            )
        };
        let good = picture(1, MAX_SIDE, MAX_PREVIEW);
        check(std::slice::from_ref(&good)).unwrap();
        let named = files(&[good.clone(), text("a"), good]);
        assert_eq!(named.len(), 2, "the file and its preview, each once");
        for bad in [
            picture(0, 1, 1),
            picture(1, MAX_SIDE + 1, 1),
            picture(1, 1, MAX_PREVIEW + 1),
        ] {
            assert!(check(&[bad]).is_err());
        }
    }
}
