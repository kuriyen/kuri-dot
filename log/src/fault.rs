//! Refusals: what is built on a log each has codes of its own, all made the
//! same.

/// Makes `Code`, `CODES` and `Fault` of a list of codes, each with what it
/// is on the wire. A [`BadId`](crate::BadId) is one of them: the list has
/// `BadId = "bad_id"`.
#[macro_export]
macro_rules! faults {
    ($($(#[$doc:meta])* $name:ident = $text:literal,)+) => {
        /// Why something was refused.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Code {
            $($(#[$doc])* $name,)+
        }

        /// Every code, for tests and documentation.
        pub const CODES: [Code; [$($text),+].len()] = [$(Code::$name),+];

        impl Code {
            /// The code as it appears on the wire.
            pub fn as_str(self) -> &'static str {
                match self {
                    $(Code::$name => $text,)+
                }
            }

            /// The code named by `s`, if it is one.
            pub fn parse(s: &str) -> Option<Code> {
                CODES.into_iter().find(|code| code.as_str() == s)
            }
        }

        impl ::std::fmt::Display for Code {
            fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                f.write_str(self.as_str())
            }
        }

        /// A refusal, printed as `<code>: <detail>`.
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub struct Fault {
            /// What to match on.
            pub code: Code,
            /// For people; never parsed.
            pub detail: String,
        }

        impl Fault {
            pub fn new(code: Code, detail: impl Into<String>) -> Fault {
                Fault {
                    code,
                    detail: detail.into(),
                }
            }

            /// Reads a fault back from what it prints; `None` if it is not
            /// one.
            pub fn parse(message: &str) -> Option<Fault> {
                let (code, detail) = message.split_once(": ")?;
                Some(Fault::new(Code::parse(code)?, detail))
            }
        }

        impl ::std::fmt::Display for Fault {
            fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                write!(f, "{}: {}", self.code, self.detail)
            }
        }

        impl ::std::error::Error for Fault {}

        impl From<$crate::BadId> for Fault {
            fn from(bad: $crate::BadId) -> Fault {
                Fault::new(Code::BadId, bad.0)
            }
        }
    };
}

#[cfg(test)]
mod tests {
    crate::faults! {
        /// A name breaks its rule.
        BadId = "bad_id",
        Other = "other",
    }

    #[test]
    fn every_code_reads_back() {
        for code in CODES {
            let fault = Fault::new(code, "a detail: with a colon");
            assert_eq!(Fault::parse(&fault.to_string()), Some(fault));
        }
        assert_eq!(Fault::parse("not_a_code: x"), None);
    }

    #[test]
    fn a_bad_id_is_the_same_fault_and_reads_as_it() {
        let bad = "a b".parse::<crate::Id>().unwrap_err();
        let fault = Fault::from(bad.clone());
        assert_eq!(fault.code, Code::BadId);
        assert_eq!(fault.to_string(), bad.to_string());
    }
}
