//! Versiones nuevas publicadas en GitHub.
use crate::{Error, Result, http};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub struct Release { pub version: String, pub url: String, pub sha256: String }

/// `repo` es "dueño/nombre" y `package` el final del nombre del fichero que vale para este aparato. Nada si ya se tiene la última o le falta el instalador con su huella.
pub async fn check(client: &reqwest::Client, repo: &str, current: &str, package: &str) -> Result<Option<Release>> {
    check_at(client, "https://api.github.com", repo, current, package).await
}
async fn check_at(client: &reqwest::Client, base: &str, repo: &str, current: &str, package: &str) -> Result<Option<Release>> {
    let r = client.get(format!("{base}/repos/{repo}/releases/latest")).header("accept", "application/vnd.github+json").send().await?;
    // Sin versiones publicadas.
    if r.status().as_u16() == 404 { return Ok(None) }
    if !r.status().is_success() { return Err(Error::Status(r.status().as_u16())) }
    let v: Value = serde_json::from_slice(&http::read_limited(r, 2 << 20).await?)?;
    let version = v["tag_name"].as_str().unwrap_or("").trim_start_matches('v').to_string();
    if numbers(&version) <= numbers(current) { return Ok(None) }
    let origin = format!("https://github.com/{repo}/releases/download/");
    Ok(v["assets"].as_array().into_iter().flatten().find_map(|a| {
        let url = a["browser_download_url"].as_str().filter(|u| u.starts_with(&origin) && u.ends_with(package))?;
        let sha256 = a["digest"].as_str()?.strip_prefix("sha256:")?;
        Some(Release { version: version.clone(), url: url.into(), sha256: sha256.into() })
    }))
}
fn numbers(v: &str) -> [u32; 3] {
    let mut n = v.split('.').map(|p| p.bytes().take_while(u8::is_ascii_digit).fold(0u32, |a, b| a.saturating_mul(10).saturating_add((b - b'0').into())));
    std::array::from_fn(|_| n.next().unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn newer_with_hash() {
        let body = |url: &str| format!(r#"{{"tag_name":"v0.10.0","assets":[{{"browser_download_url":"{url}","digest":"sha256:ab"}}]}}"#);
        let good = body("https://github.com/a/b/releases/download/v0.10.0/Lumbra-0.10.0-x64.exe");
        let (base, _) = http::mock::serve(move |_, _| (200, good.clone())).await;
        let c = http::client().unwrap();
        assert_eq!(check_at(&c, &base, "a/b", "0.9.9", "-x64.exe").await.unwrap().unwrap().version, "0.10.0");
        assert_eq!(check_at(&c, &base, "a/b", "0.9.9", "-arm64-v8a.apk").await.unwrap(), None);
        assert_eq!(check_at(&c, &base, "a/b", "0.10.0", "-x64.exe").await.unwrap(), None);
        let bad = body("https://otro.example/Lumbra-0.10.0-x64.exe");
        let (base, _) = http::mock::serve(move |_, _| (200, bad.clone())).await;
        assert_eq!(check_at(&c, &base, "a/b", "0.1.0", "-x64.exe").await.unwrap(), None);
    }
}
