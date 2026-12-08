//! The collation keywords of a language tag's Unicode extension (`-u-`), for
//! the platforms that take them as collator options.

/// A collator's `kf` Unicode extension: which case sorts first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum CaseFirst {
    Upper,
    Lower,
    Off,
}

impl CaseFirst {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            CaseFirst::Upper => "upper",
            CaseFirst::Lower => "lower",
            CaseFirst::Off => "false",
        }
    }
}

/// The collation keywords of a BCP 47 language tag's Unicode extension, for
/// the platforms that take them as options rather than in the tag. A keyword
/// whose value isn't valid for it is left out.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct CollationKeywords {
    /// `co`, such as `phonebk`.
    pub(crate) collation: Option<String>,
    /// `kf`.
    pub(crate) case_first: Option<CaseFirst>,
    /// `kn`.
    pub(crate) numeric: Option<bool>,
}

impl CollationKeywords {
    pub(crate) fn parse(tag: &str) -> Self {
        let tag = tag.to_ascii_lowercase();
        let mut keywords = CollationKeywords::default();
        let mut in_u = false;
        let mut key: Option<&str> = None;
        let mut co_val = String::new();
        let mut co_valid = true;
        let mut val_count = 0usize;
        let mut single_val = "";
        let mut iter = tag.split(['-', '_']);

        loop {
            let subtag = iter.next();
            if let Some(s) = subtag
                && s.len() > 2
            {
                if let Some(k) = key {
                    if k == "co" {
                        if s.len() <= 8 && s.bytes().all(|b| b.is_ascii_alphanumeric()) {
                            if !co_val.is_empty() {
                                co_val.push('-');
                            }
                            co_val.push_str(s);
                        } else {
                            co_valid = false;
                        }
                    } else {
                        single_val = s;
                        val_count += 1;
                    }
                }
                continue;
            }
            match key.take() {
                Some("co") if keywords.collation.is_none() && co_valid && !co_val.is_empty() => {
                    keywords.collation = Some(std::mem::take(&mut co_val));
                }
                Some("kf") if keywords.case_first.is_none() && val_count == 1 => {
                    keywords.case_first = match single_val {
                        "upper" => Some(CaseFirst::Upper),
                        "lower" => Some(CaseFirst::Lower),
                        "false" => Some(CaseFirst::Off),
                        _ => None,
                    };
                }
                Some("kn") if keywords.numeric.is_none() && val_count <= 1 => {
                    keywords.numeric = match (val_count, single_val) {
                        (0, _) | (1, "true") => Some(true),
                        (1, "false") => Some(false),
                        _ => None,
                    };
                }
                _ => {}
            }
            co_val.clear();
            co_valid = true;
            val_count = 0;
            single_val = "";
            let Some(s) = subtag else { break };
            if s.len() == 2 && in_u {
                key = Some(s);
            } else {
                if s == "x" {
                    break;
                }
                in_u = s == "u";
            }
        }
        keywords
    }

    /// `base`, a language tag without extensions, with these keywords in
    /// canonical order.
    pub(crate) fn append_to(&self, base: &str) -> String {
        let mut tag = base.to_owned();
        if self.collation.is_none() && self.case_first.is_none() && self.numeric.is_none() {
            return tag;
        }
        tag.push_str("-u");
        if let Some(collation) = &self.collation {
            tag.push_str("-co-");
            tag.push_str(collation);
        }
        if let Some(case_first) = self.case_first {
            tag.push_str("-kf-");
            tag.push_str(case_first.as_str());
        }
        match self.numeric {
            Some(true) => tag.push_str("-kn"),
            Some(false) => tag.push_str("-kn-false"),
            None => {}
        }
        tag
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collation_keywords_come_from_the_unicode_extension() {
        let keywords = CollationKeywords::parse("de-DE-u-co-phonebk-kn");
        assert_eq!(keywords.collation.as_deref(), Some("phonebk"));
        assert_eq!(keywords.numeric, Some(true));
        assert_eq!(keywords.append_to("de-DE"), "de-DE-u-co-phonebk-kn");

        let keywords = CollationKeywords::parse("en-US-u-ca-buddhist-KF-Upper-kn-false-x-u-co-x");
        assert_eq!(keywords.append_to("en-US"), "en-US-u-kf-upper-kn-false");
        assert_eq!(CollationKeywords::parse("en-US-u-kn-true").append_to("en-US"), "en-US-u-kn");
        assert_eq!(CollationKeywords::parse("en-u-kf-sideways-kn-maybe").append_to("en"), "en");
        assert_eq!(CollationKeywords::parse("en-a-co-xyz-u-co-big5han").collation.as_deref(), Some("big5han"));
        assert_eq!(CollationKeywords::parse("en-co-phonebk"), CollationKeywords::default());
        assert_eq!(CollationKeywords::parse("not a tag"), CollationKeywords::default());
    }
}
