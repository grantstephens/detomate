//! The Turnstile-compatible API: sites, `siteverify` and outcome feedback.
//! Contract: `docs/contracts/shadow.md`, section 2.

use std::path::Path;

use detomate_token::{ResponseClaims, TokenError, TokenService};
use http::HeaderValue;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::config::{TurnstileCfg, is_word};
use crate::flow::Flow;
use crate::record::{OutcomeLine, VerifyLine, rfc3339};

/// Largest `siteverify` or `outcome` body, bytes.
pub const MAX_BODY: usize = 8 * 1024;
/// Client files a deployment with sites needs in `service.assets_dir`.
const ASSETS: [&str; 2] = ["api.js", "frame.js"];
const MIN_SECRET_LEN: usize = 32;
/// Turnstile's dummy secrets and the error each one answers with.
const TEST_SECRETS: [(&str, Option<&str>); 3] = [
    ("1x0000000000000000000000000000000AA", None),
    (
        "2x0000000000000000000000000000000AA",
        Some("invalid-input-response"),
    ),
    (
        "3x0000000000000000000000000000000AA",
        Some("timeout-or-duplicate"),
    ),
];
const CSP: &str = "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; worker-src 'self'; \
                   connect-src 'self'; img-src 'self'; style-src 'unsafe-inline'; frame-ancestors";

/// One configured site.
pub struct Site {
    pub key: String,
    pub shadow: bool,
    hostnames: Vec<String>,
    /// SHA-256 of the secret; `None` when the site has no `siteverify`.
    secret: Option<[u8; 32]>,
    /// The `Content-Security-Policy` of the site's challenge frame.
    pub frame_csp: HeaderValue,
}

impl Site {
    /// Whether a page of `host` may embed this site's widget.
    pub fn allows(&self, host: &str) -> bool {
        self.hostnames.iter().any(|h| h == host)
    }
}

/// What a `start` of a widget flow said about itself, kept with its load until the terminal reply.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SiteVisit {
    pub sitekey: String,
    pub host: String,
    pub action: String,
    pub cdata: String,
}

/// The configured sites.
pub struct Turnstile {
    sites: Vec<Site>,
    test_keys: bool,
}

/// Who presented a secret.
enum Caller<'a> {
    Site(&'a Site),
    Test(Option<&'static str>),
}

/// The fields of a `siteverify` or `outcome` request; anything else is ignored.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Fields {
    secret: Option<String>,
    response: Option<String>,
    run: Option<String>,
    outcome: Option<String>,
}

impl Fields {
    /// A JSON or url-encoded form body; `None` when it is neither.
    pub fn parse(content_type: Option<&str>, body: &[u8]) -> Option<Self> {
        let kind = content_type
            .and_then(|v| v.split(';').next())
            .map_or("", str::trim);
        if kind.eq_ignore_ascii_case("application/json") {
            return serde_json::from_slice(body).ok();
        }
        if !kind.is_empty() && !kind.eq_ignore_ascii_case("application/x-www-form-urlencoded") {
            return None;
        }
        let mut out = Self::default();
        for (name, value) in form_urlencoded::parse(body) {
            let slot = match &*name {
                "secret" => &mut out.secret,
                "response" => &mut out.response,
                "run" => &mut out.run,
                "outcome" => &mut out.outcome,
                _ => continue,
            };
            *slot = Some(value.into_owned());
        }
        Some(out)
    }
}

/// What the token a site presented says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Would {
    Pass,
    Refuse,
    Missing,
    Invalid,
    Expired,
    Duplicate,
}

impl Would {
    /// Why an enforcing site refuses it.
    fn error(self) -> Option<&'static str> {
        match self {
            Self::Pass => None,
            Self::Missing => Some("missing-input-response"),
            Self::Refuse | Self::Invalid => Some("invalid-input-response"),
            Self::Expired | Self::Duplicate => Some("timeout-or-duplicate"),
        }
    }
}

/// The `siteverify` reply.
#[derive(Debug, Default, Serialize)]
pub struct VerifyReply {
    success: bool,
    #[serde(rename = "error-codes")]
    error_codes: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    challenge_ts: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    hostname: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    action: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cdata: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    detomate: Option<Detail>,
}

#[derive(Debug, Serialize)]
struct Detail {
    #[serde(skip_serializing_if = "Option::is_none")]
    run: Option<String>,
    would: Would,
}

impl VerifyReply {
    pub fn failed(code: &'static str) -> Self {
        Self {
            error_codes: vec![code],
            ..Self::default()
        }
    }

    fn describe(&mut self, c: ResponseClaims) {
        self.challenge_ts = Some(rfc3339(c.iat_ms));
        self.hostname = Some(c.host);
        self.action = Some(c.action);
        self.cdata = Some(c.cdata);
    }
}

/// The `outcome` reply.
#[derive(Debug, Serialize)]
pub struct OutcomeReply {
    success: bool,
    #[serde(rename = "error-codes")]
    error_codes: Vec<&'static str>,
}

impl OutcomeReply {
    pub fn failed(code: &'static str) -> Self {
        Self {
            success: false,
            error_codes: vec![code],
        }
    }
}

impl Turnstile {
    /// The sites of `cfg`, their secrets read through `env`; `None` without sites. With sites the
    /// client files they are served must be there.
    pub fn new(
        cfg: &TurnstileCfg,
        assets_dir: &Path,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Option<Self>, String> {
        if cfg.sites.is_empty() {
            return Ok(None);
        }
        for file in ASSETS {
            if !assets_dir.join(file).is_file() {
                return Err(format!("{file} is missing from service.assets_dir"));
            }
        }
        let mut sites: Vec<Site> = Vec::with_capacity(cfg.sites.len());
        for s in &cfg.sites {
            let key = &s.sitekey;
            let secret = match &s.secret_env {
                None => None,
                Some(name) => {
                    let value =
                        env(name).ok_or_else(|| format!("site `{key}`: {name} is not set"))?;
                    let value = value.trim();
                    if value.chars().count() < MIN_SECRET_LEN {
                        return Err(format!(
                            "site `{key}`: {name} must hold at least {MIN_SECRET_LEN} characters"
                        ));
                    }
                    Some(<[u8; 32]>::from(Sha256::digest(value)))
                }
            };
            if secret.is_some()
                && let Some(other) = sites.iter().find(|o| o.secret == secret)
            {
                return Err(format!("sites `{}` and `{key}` share a secret", other.key));
            }
            let mut csp = CSP.to_owned();
            for host in &s.hostnames {
                if host == "localhost" || host == "127.0.0.1" {
                    csp.push_str(&format!(" http://{host}:*"));
                } else {
                    csp.push_str(&format!(" https://{host}"));
                }
            }
            sites.push(Site {
                key: key.clone(),
                shadow: s.shadow,
                hostnames: s.hostnames.clone(),
                secret,
                frame_csp: HeaderValue::from_str(&csp)
                    .map_err(|_| format!("site `{key}`: hostnames do not fit a header"))?,
            });
        }
        Ok(Some(Self {
            sites,
            test_keys: cfg.test_keys,
        }))
    }

    pub fn site(&self, sitekey: &str) -> Option<&Site> {
        self.sites.iter().find(|s| s.key == sitekey)
    }

    /// The `turnstile` object of a `start`; `None` for an unknown sitekey, a host the site does
    /// not list or a bad field.
    pub fn visit(&self, object: serde_json::Value) -> Option<SiteVisit> {
        #[derive(Deserialize)]
        struct Body {
            sitekey: String,
            host: String,
            #[serde(default)]
            action: String,
            #[serde(default)]
            cdata: String,
        }
        let b: Body = serde_json::from_value(object).ok()?;
        let word = |s: &str, max| s.is_empty() || is_word(s, max);
        (self.site(&b.sitekey)?.allows(&b.host) && word(&b.action, 32) && word(&b.cdata, 255))
            .then_some(SiteVisit {
                sitekey: b.sitekey,
                host: b.host,
                action: b.action,
                cdata: b.cdata,
            })
    }

    /// Whose secret this is, compared against every one in constant time.
    fn caller(&self, secret: &str) -> Option<Caller<'_>> {
        let given = Sha256::digest(secret);
        let mut found = None;
        if self.test_keys {
            for (dummy, error) in TEST_SECRETS {
                if bool::from(Sha256::digest(dummy).ct_eq(&given)) {
                    found = Some(Caller::Test(error));
                }
            }
        }
        for site in &self.sites {
            if let Some(hash) = &site.secret
                && bool::from(hash[..].ct_eq(&given[..]))
            {
                found = Some(Caller::Site(site));
            }
        }
        found
    }

    fn authenticate(&self, secret: Option<&str>) -> Result<Caller<'_>, &'static str> {
        match secret {
            None | Some("") => Err("missing-input-secret"),
            Some(s) => self.caller(s).ok_or("invalid-input-secret"),
        }
    }

    /// Answer a `siteverify`; `req` is `None` for a body that could not be read.
    pub fn siteverify(&self, flow: &Flow, req: Option<Fields>, now_ms: u64) -> VerifyReply {
        let Some(req) = req else {
            return VerifyReply::failed("bad-request");
        };
        let token = req.response.as_deref().unwrap_or("");
        let site = match self.authenticate(req.secret.as_deref()) {
            Err(code) => return VerifyReply::failed(code),
            Ok(Caller::Test(error)) => return test_reply(token, error, now_ms),
            Ok(Caller::Site(site)) => site,
        };
        let (would, claims) = match judge(&flow.tokens, site, token, now_ms) {
            Ok(j) => j,
            Err(e) => {
                tracing::error!("siteverify: {e}");
                return VerifyReply::failed("internal-error");
            }
        };
        let success = site.shadow || would == Would::Pass;
        // The signature held, so the run is real even when the token is no good to this site.
        // A visitor who opted out is not written down, and the site gets no run to report on.
        let quiet = claims.as_ref().is_some_and(|c| c.quiet);
        let run = claims.as_ref().filter(|_| !quiet).map(|c| c.run.clone());
        if let Some(r) = flow.recorder.as_ref().filter(|_| !quiet) {
            r.write_verify(&VerifyLine {
                ts: now_ms,
                stage: "verify",
                site: &site.key,
                rel: &flow.rel,
                run: run.as_deref(),
                would,
                shadow: site.shadow,
                success,
            });
        }
        let mut reply = VerifyReply {
            success,
            error_codes: would.error().filter(|_| !success).into_iter().collect(),
            detomate: Some(Detail { run, would }),
            ..VerifyReply::default()
        };
        if let Some(c) = claims.filter(|c| c.sitekey == site.key) {
            reply.describe(c);
        }
        reply
    }

    /// Take a site's word on what a run turned out to be.
    pub fn outcome(&self, flow: &Flow, req: Option<Fields>, now_ms: u64) -> OutcomeReply {
        let Some(req) = req else {
            return OutcomeReply::failed("bad-request");
        };
        let caller = match self.authenticate(req.secret.as_deref()) {
            Ok(c) => c,
            Err(code) => return OutcomeReply::failed(code),
        };
        let (Some(run), Some(outcome @ ("real" | "spam"))) =
            (req.run.as_deref(), req.outcome.as_deref())
        else {
            return OutcomeReply::failed("bad-request");
        };
        if !is_word(run, 64) {
            return OutcomeReply::failed("bad-request");
        }
        if let (Caller::Site(site), Some(r)) = (caller, &flow.recorder) {
            r.write_outcome(&OutcomeLine {
                ts: now_ms,
                stage: "outcome",
                site: &site.key,
                rel: &flow.rel,
                run,
                outcome,
            });
        }
        OutcomeReply {
            success: true,
            error_codes: Vec::new(),
        }
    }
}

/// What `token` is to `site`. A token of this site that is in time is spent by asking.
fn judge(
    tokens: &TokenService,
    site: &Site,
    token: &str,
    now_ms: u64,
) -> Result<(Would, Option<ResponseClaims>), TokenError> {
    if token.is_empty() {
        return Ok((Would::Missing, None));
    }
    let claims = match tokens.open_response(token) {
        Ok(c) => c,
        Err(e @ TokenError::Storage(_)) => return Err(e),
        Err(_) => return Ok((Would::Invalid, None)),
    };
    let would = if claims.sitekey != site.key {
        Would::Invalid
    } else if claims.expired(now_ms) {
        Would::Expired
    } else if !tokens.spend_response(token, &claims, now_ms)? {
        Would::Duplicate
    } else if claims.pass {
        Would::Pass
    } else {
        Would::Refuse
    };
    Ok((would, Some(claims)))
}

fn test_reply(token: &str, error: Option<&'static str>, now_ms: u64) -> VerifyReply {
    if token.is_empty() {
        return VerifyReply::failed("missing-input-response");
    }
    if let Some(code) = error {
        return VerifyReply::failed(code);
    }
    let mut reply = VerifyReply {
        success: true,
        detomate: Some(Detail {
            run: Some("test".into()),
            would: Would::Pass,
        }),
        ..VerifyReply::default()
    };
    reply.describe(ResponseClaims {
        sitekey: String::new(),
        host: "localhost".into(),
        action: String::new(),
        cdata: String::new(),
        run: String::new(),
        iat_ms: now_ms,
        pass: true,
        quiet: false,
    });
    reply
}
