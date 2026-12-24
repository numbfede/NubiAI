//! Finding and checking new versions on GitHub Releases. Nothing here replaces files: see win/update.rs.
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::time::Duration;

pub const REPO: &str = "numbfede/NubiAI";
const LIMIT: u64 = 120 << 20;

pub type Version = (u32, u32, u32);

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: Version,
    pub url: String,
    pub size: u64,
    pub sha256: String,
    pub notes: String,
}

/// "v1.2.3" or "1.2.3", and nothing else.
pub fn version(s: &str) -> Option<Version> {
    let mut p = s.trim().trim_start_matches('v').split('.').map(|n| n.parse().ok());
    let v = (p.next()??, p.next()??, p.next()??);
    p.next().is_none().then_some(v)
}
pub fn current() -> Version {
    version(env!("CARGO_PKG_VERSION")).unwrap_or((0, 0, 0))
}
pub fn show(v: Version) -> String {
    format!("{}.{}.{}", v.0, v.1, v.2)
}

/// Where to ask, and what every download address must start with.
#[derive(Clone)]
pub struct Source {
    pub latest: String,
    pub files: String,
}

impl Source {
    pub fn github() -> Source {
        Source { latest: format!("https://api.github.com/repos/{REPO}/releases/latest"), files: format!("https://github.com/{REPO}/releases/download/") }
    }
    /// A pretend GitHub on this same PC, for tests. Any other address is ignored.
    pub fn here() -> Source {
        match std::env::var("NUBI_TEST_UPDATES") {
            Ok(u) if u.starts_with("http://127.0.0.1:") => Source { latest: format!("{u}/latest"), files: format!("{u}/files/") },
            _ => Source::github(),
        }
    }
}

/// GitHub's answer, if it holds a complete, final release with a checksum.
pub fn parse(v: &Value, src: &Source) -> Option<Release> {
    if v["draft"] == true || v["prerelease"] == true {
        return None;
    }
    let a = v["assets"].as_array()?.iter().find(|a| a["name"] == "NUBI.exe")?;
    let url = a["browser_download_url"].as_str()?;
    let sha = a["digest"].as_str()?.strip_prefix("sha256:")?.to_lowercase();
    let size = a["size"].as_u64()?;
    let fine = url.starts_with(&src.files) && !url.contains("..") && sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit()) && size > 0 && size < LIMIT;
    if !fine {
        return None;
    }
    Some(Release { version: version(v["tag_name"].as_str()?)?, url: url.into(), size, sha256: sha, notes: first_line(v["body"].as_str().unwrap_or("")) })
}

/// The first real sentence of the notes, without Markdown.
fn first_line(s: &str) -> String {
    let l = s.lines().map(|l| l.trim_start_matches(['#', '-', '*', ' ']).trim()).find(|l| !l.is_empty()).unwrap_or("");
    crate::actions::shorten(&l.replace(['*', '`'], ""), 140)
}

fn get(url: &str) -> Result<ureq::Response, String> {
    let http = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(10)).timeout_read(Duration::from_secs(40)).build();
    let ask = |h: &ureq::Agent| h.get(url).set("User-Agent", "NUBI").call();
    match ask(&http) {
        Err(ureq::Error::Transport(e)) => match crate::brain::system_tls() {
            Some(h) => ask(&h).map_err(|e| e.to_string()),
            None => Err(e.to_string()),
        },
        r => r.map_err(|e| e.to_string()),
    }
}

/// `Ok(None)` when there is nothing newer.
pub fn check(src: &Source, now: Version) -> Result<Option<Release>, String> {
    let v: Value = match get(&src.latest) {
        Ok(r) => r.into_json().map_err(|e| e.to_string())?,
        Err(e) if e.contains("404") => return Ok(None), // nothing published yet
        Err(e) => return Err(e),
    };
    Ok(parse(&v, src).filter(|r| r.version > now))
}

/// The program, only if every byte is what the release promised.
pub fn download(r: &Release) -> Result<Vec<u8>, String> {
    let mut b = Vec::with_capacity(r.size as usize);
    get(&r.url)?.into_reader().take(r.size + 1).read_to_end(&mut b).map_err(|e| e.to_string())?;
    verify(r, &b)?;
    Ok(b)
}

pub fn verify(r: &Release, b: &[u8]) -> Result<(), String> {
    let sum: String = Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect();
    if b.len() as u64 != r.size || sum != r.sha256 {
        return Err("the download doesn't match its checksum".into());
    }
    if !b.starts_with(b"MZ") {
        return Err("the download isn't a program".into());
    }
    Ok(())
}
