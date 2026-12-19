//! Minimal user-agent classification: just enough to compare a claim against
//! measurements. Not a general UA parser.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Chrome,
    Edge,
    Firefox,
    Safari,
    /// A self-declared HTTP library or CLI tool (name given).
    Library(&'static str),
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Windows,
    Mac,
    Linux,
    Android,
    Ios,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Device {
    Desktop,
    Phone,
    Tablet,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ua {
    pub family: Family,
    /// Major version of the browser, when present.
    pub major: Option<u32>,
    pub os: Os,
    pub device: Device,
    /// UA says `HeadlessChrome`.
    pub headless: bool,
    /// The engine is Chromium's: Chrome, Edge, Opera and Samsung Internet on a desktop or
    /// Android, which all say `Chrome/`. Not Firefox, not Safari, and not the iOS builds of
    /// Chrome and Edge (`CriOS`, `EdgiOS`), which run WebKit.
    pub chromium: bool,
}

impl Ua {
    pub fn claims_browser(&self) -> bool {
        matches!(
            self.family,
            Family::Chrome | Family::Edge | Family::Firefox | Family::Safari
        )
    }
}

const LIBRARIES: &[(&str, &str)] = &[
    ("python-requests", "python-requests"),
    ("python-urllib", "python-urllib"),
    ("aiohttp", "aiohttp"),
    ("httpx", "httpx"),
    ("curl/", "curl"),
    ("wget/", "wget"),
    ("go-http-client", "go-http-client"),
    ("okhttp", "okhttp"),
    ("apache-httpclient", "apache-httpclient"),
    ("java/", "java"),
    ("libwww-perl", "libwww-perl"),
    ("scrapy", "scrapy"),
    ("node-fetch", "node-fetch"),
    ("axios", "axios"),
    ("undici", "undici"),
    ("reqwest", "reqwest"),
    ("guzzle", "guzzle"),
];

fn major_after(ua: &str, token: &str) -> Option<u32> {
    let i = ua.find(token)? + token.len();
    let digits: String = ua[i..]
        .chars()
        .take_while(char::is_ascii_digit)
        .take(6)
        .collect();
    digits.parse().ok()
}

pub fn parse(ua: &str) -> Ua {
    // Bound the scan; real user agents are far shorter.
    let ua = match ua.char_indices().nth(1024) {
        Some((i, _)) => &ua[..i],
        None => ua,
    };
    let lower = ua.to_ascii_lowercase();

    let os = if lower.contains("iphone") || lower.contains("ipad") || lower.contains("ipod") {
        Os::Ios
    } else if lower.contains("android") {
        Os::Android
    } else if lower.contains("windows nt") {
        Os::Windows
    } else if lower.contains("macintosh") || lower.contains("mac os x") {
        Os::Mac
    } else if lower.contains("linux") || lower.contains("x11") || lower.contains("cros") {
        Os::Linux
    } else {
        Os::Other
    };

    let device = match os {
        Os::Windows | Os::Mac | Os::Linux => Device::Desktop,
        Os::Ios if lower.contains("ipad") => Device::Tablet,
        Os::Ios => Device::Phone,
        Os::Android if lower.contains("mobile") => Device::Phone,
        Os::Android => Device::Tablet,
        Os::Other => Device::Unknown,
    };

    let headless = lower.contains("headlesschrome");

    let (family, major) = if let Some((_, name)) = LIBRARIES.iter().find(|(t, _)| lower.contains(t))
    {
        (Family::Library(name), None)
    } else if ua.contains("Edg/") || ua.contains("EdgA/") || ua.contains("EdgiOS/") {
        let m = major_after(ua, "Edg/")
            .or_else(|| major_after(ua, "EdgA/"))
            .or_else(|| major_after(ua, "EdgiOS/"));
        (Family::Edge, m)
    } else if ua.contains("Firefox/") || ua.contains("FxiOS/") {
        (
            Family::Firefox,
            major_after(ua, "Firefox/").or_else(|| major_after(ua, "FxiOS/")),
        )
    } else if ua.contains("Chrome/") || ua.contains("CriOS/") {
        (
            Family::Chrome,
            major_after(ua, "Chrome/").or_else(|| major_after(ua, "CriOS/")),
        )
    } else if ua.contains("Safari/") && ua.contains("Version/") {
        (Family::Safari, major_after(ua, "Version/"))
    } else {
        (Family::Other, None)
    };

    let chromium = matches!(family, Family::Chrome | Family::Edge)
        && !lower.contains("crios/")
        && !lower.contains("edgios/");

    Ua {
        family,
        major,
        os,
        device,
        headless,
        chromium,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHROME_WIN: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";
    const SAFARI_IPHONE: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 17_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.5 Mobile/15E148 Safari/604.1";
    const CHROME_ANDROID: &str = "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Mobile Safari/537.36";

    #[test]
    fn classifies_common_agents() {
        let u = parse(CHROME_WIN);
        assert_eq!(
            (u.family, u.major, u.os, u.device),
            (Family::Chrome, Some(126), Os::Windows, Device::Desktop)
        );
        let u = parse(SAFARI_IPHONE);
        assert_eq!(
            (u.family, u.major, u.device),
            (Family::Safari, Some(17), Device::Phone)
        );
        let u = parse(CHROME_ANDROID);
        assert_eq!(
            (u.family, u.os, u.device),
            (Family::Chrome, Os::Android, Device::Phone)
        );
        assert_eq!(
            parse(&CHROME_ANDROID.replace("Mobile ", "")).device,
            Device::Tablet
        );
        assert_eq!(
            parse("Mozilla/5.0 (X11; Linux x86_64; rv:128.0) Gecko/20100101 Firefox/128.0").family,
            Family::Firefox
        );
        assert_eq!(
            parse(&format!("{CHROME_WIN} Edg/126.0.0.0")).family,
            Family::Edge
        );
    }

    #[test]
    fn libraries_and_headless() {
        assert_eq!(
            parse("python-requests/2.31.0").family,
            Family::Library("python-requests")
        );
        assert_eq!(parse("curl/8.5.0").family, Family::Library("curl"));
        assert!(parse(&CHROME_WIN.replace("Chrome/", "HeadlessChrome/")).headless);
        assert!(!parse("curl/8.5.0").claims_browser());
    }

    #[test]
    fn chromium_family_only() {
        assert!(parse(CHROME_WIN).chromium);
        assert!(parse(CHROME_ANDROID).chromium);
        assert!(parse(&format!("{CHROME_WIN} Edg/126.0.0.0")).chromium);
        assert!(parse(&format!("{CHROME_WIN} OPR/110.0.0.0")).chromium);
        assert!(parse(&format!("{CHROME_ANDROID} SamsungBrowser/25.0")).chromium);
        assert!(!parse(SAFARI_IPHONE).chromium);
        assert!(
            !parse("Mozilla/5.0 (X11; Linux x86_64; rv:128.0) Gecko/20100101 Firefox/128.0")
                .chromium
        );
        // The iOS builds of Chrome and Edge run WebKit.
        assert!(!parse("Mozilla/5.0 (iPhone; CPU iPhone OS 17_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) CriOS/126.0.0.0 Mobile/15E148 Safari/604.1").chromium);
        assert!(!parse("curl/8.5.0").chromium);
    }

    #[test]
    fn hostile_input_does_not_panic() {
        for s in [
            "",
            "Chrome/",
            "Chrome/99999999999999999999",
            &"é".repeat(5000),
            &"Chrome/1".repeat(2000),
        ] {
            let _ = parse(s);
        }
    }
}
