//! Core-side validation. The core rejects malformed module declarations and results.

use crate::{
    MAX_CAP, MAX_EVIDENCE, MAX_REASON_CHARS, PROTO_VERSION,
    module::{ModuleDecl, ModuleOutput},
};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ValidationError {
    #[error("unsupported version {0}")]
    Version(u8),
    #[error("invalid module name")]
    Name,
    #[error("module declares no feeds")]
    NoFeeds,
    #[error("weight or cap is not a finite non-negative number, or cap exceeds MAX_CAP")]
    Weight,
    #[error("output must carry either evidence or a no-opinion, not both or neither")]
    Shape,
    #[error("too many evidence items ({0})")]
    TooMany(usize),
    #[error("strength must be finite and within 0..=1")]
    Strength,
    #[error("evidence feeds a score the module did not declare")]
    UndeclaredFeed,
    #[error("more than one evidence item for the same feed")]
    DuplicateFeed,
    #[error("reason text empty or too long")]
    Reason,
}

pub fn validate_decl(d: &ModuleDecl) -> Result<(), ValidationError> {
    if d.v == 0 || d.v > PROTO_VERSION {
        return Err(ValidationError::Version(d.v));
    }
    let name_ok = !d.n.is_empty()
        && d.n.len() <= 64
        && d.n
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    if !name_ok {
        return Err(ValidationError::Name);
    }
    if d.feeds.is_empty() {
        return Err(ValidationError::NoFeeds);
    }
    let ok = |x: f32| x.is_finite() && x >= 0.0;
    if !ok(d.w) || !ok(d.cap) || d.cap > MAX_CAP {
        return Err(ValidationError::Weight);
    }
    Ok(())
}

pub fn validate_output(d: &ModuleDecl, o: &ModuleOutput) -> Result<(), ValidationError> {
    if o.v == 0 || o.v > PROTO_VERSION {
        return Err(ValidationError::Version(o.v));
    }
    if o.ev.is_empty() == o.no.is_none() {
        return Err(ValidationError::Shape);
    }
    if o.ev.len() > MAX_EVIDENCE {
        return Err(ValidationError::TooMany(o.ev.len()));
    }
    for e in &o.ev {
        if !e.str.is_finite() || !(0.0..=1.0).contains(&e.str) {
            return Err(ValidationError::Strength);
        }
        if !d.feeds.contains(&e.feed) {
            return Err(ValidationError::UndeclaredFeed);
        }
        if o.ev.iter().filter(|x| x.feed == e.feed).count() > 1 {
            return Err(ValidationError::DuplicateFeed);
        }
        let n = e.why.chars().count();
        if n == 0 || n > MAX_REASON_CHARS {
            return Err(ValidationError::Reason);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::module::*;
    use rmpv::Value;

    fn decl() -> ModuleDecl {
        ModuleDecl {
            v: PROTO_VERSION,
            n: "clock".into(),
            ver: "1".into(),
            needs: vec![Need::ClientScript],
            feeds: vec![Feed::Bot],
            silence: Silence::Mild,
            stage: Stage::Probe,
            w: 0.5,
            cap: 0.5,
        }
    }

    fn ev(strength: f32, feed: Feed) -> Evidence {
        Evidence {
            val: Value::Nil,
            dir: Direction::Bot,
            feed,
            str: strength,
            why: "x".into(),
            hard: false,
        }
    }

    #[test]
    fn rejects_bad_strength_and_nan() {
        for s in [f32::NAN, f32::INFINITY, -0.1, 1.1] {
            let o = ModuleOutput::evidence(vec![ev(s, Feed::Bot)]);
            assert_eq!(validate_output(&decl(), &o), Err(ValidationError::Strength));
        }
    }

    #[test]
    fn rejects_undeclared_feed() {
        let o = ModuleOutput::evidence(vec![ev(0.5, Feed::Proxy)]);
        assert_eq!(
            validate_output(&decl(), &o),
            Err(ValidationError::UndeclaredFeed)
        );
    }

    #[test]
    fn rejects_two_items_for_one_feed() {
        let o = ModuleOutput::evidence(vec![ev(0.5, Feed::Bot), ev(0.5, Feed::Bot)]);
        assert_eq!(
            validate_output(&decl(), &o),
            Err(ValidationError::DuplicateFeed)
        );
    }

    #[test]
    fn rejects_both_or_neither() {
        let mut o = ModuleOutput::evidence(vec![ev(0.5, Feed::Bot)]);
        o.no = Some(NoOpinion::Neutral);
        assert_eq!(validate_output(&decl(), &o), Err(ValidationError::Shape));
        o.ev.clear();
        o.no = None;
        assert_eq!(validate_output(&decl(), &o), Err(ValidationError::Shape));
    }

    #[test]
    fn rejects_unbounded_decl() {
        let mut d = decl();
        d.cap = 100.0;
        assert_eq!(validate_decl(&d), Err(ValidationError::Weight));
        d.cap = f32::NAN;
        assert_eq!(validate_decl(&d), Err(ValidationError::Weight));
    }

    #[test]
    fn accepts_good() {
        assert_eq!(validate_decl(&decl()), Ok(()));
        let o = ModuleOutput::evidence(vec![ev(0.5, Feed::Bot)]);
        assert_eq!(validate_output(&decl(), &o), Ok(()));
        assert_eq!(
            validate_output(&decl(), &ModuleOutput::no_opinion(NoOpinion::NoAnswer)),
            Ok(())
        );
    }
}
