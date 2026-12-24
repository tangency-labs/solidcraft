//! Native GitHub HTTPS requests shared by plugin installation and desktop updates.

use super::github::FetchError;

/// Maximum size of a desktop update package (one GiB).
pub const MAX_PACKAGE: u64 = 1 << 30;

/// The release list Help ▸ Versions reads (`releases?per_page=…`): each release in it carries
/// its notes and every asset, about 150 KB, so a page needs more room than one release.
pub const RELEASE_LIST: &str = "https://api.github.com/repos/tangency-labs/solidcraft/releases?";

/// What a GET may read: [`RELEASE_LIST`] pages up to 8 MB, anything else 1 MB.
pub fn get_limit(url: &str) -> u64 {
    if url.starts_with(RELEASE_LIST) { 8 << 20 } else { 1 << 20 }
}

/// Proxy settings read from the macOS system configuration, before the process starts.
#[cfg(any(target_os = "macos", test))]
#[derive(Debug, Default, PartialEq, Eq)]
struct MacProxy {
    http: Option<String>,
    secure: Option<String>,
    exceptions: Vec<String>,
}

#[cfg(target_os = "macos")]
impl MacProxy {
    /// Pick the proxy ureq should use, or `None` to keep its environment-derived default.
    fn to_ureq(&self) -> Option<ureq::Proxy> {
        let from_system = |value: &str, protocol| {
            let (host, port) = value.rsplit_once(':')?;
            let port = port.parse::<u16>().ok()?;
            ureq::Proxy::builder(protocol).host(host).port(port).no_proxy_patterns(&self.exceptions).build().ok()
        };
        if let Some(system) = self.secure.as_deref().or(self.http.as_deref()) {
            return from_system(system, ureq::ProxyProtocol::Http);
        }
        None
    }
}

#[cfg(target_os = "macos")]
trait ProxyBuilderNoProxyExt {
    fn no_proxy_patterns(self, patterns: &[String]) -> Self;
}

#[cfg(target_os = "macos")]
impl ProxyBuilderNoProxyExt for ureq::ProxyBuilder {
    fn no_proxy_patterns(mut self, patterns: &[String]) -> Self {
        for pattern in patterns {
            self = self.no_proxy(pattern);
        }
        // ureq only reads NO_PROXY together with an environment proxy; the macOS fallback
        // must still honour it when only the system proxy is configured.
        for key in ["NO_PROXY", "no_proxy"] {
            if let Ok(value) = std::env::var(key) {
                for pattern in value.split(',') {
                    self = self.no_proxy(pattern.trim());
                }
            }
        }
        self
    }
}

#[cfg(any(target_os = "macos", test))]
fn read_scutil_output<R: std::io::Read>(reader: R) -> Option<String> {
    use std::io::Read;
    const MAX_OUTPUT: u64 = 4096;
    let mut output = String::new();
    // Read one byte past the limit so an oversized configuration is rejected instead of
    // parsing a truncated prefix (which could end inside a hostname).
    reader.take(MAX_OUTPUT + 1).read_to_string(&mut output).ok()?;
    (output.len() as u64 <= MAX_OUTPUT).then_some(output)
}

#[cfg(target_os = "macos")]
fn mac_proxy() -> Option<MacProxy> {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    const TIMEOUT: Duration = Duration::from_secs(2);
    let mut child =
        Command::new("/usr/sbin/scutil").args(["--proxy"]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(None) if started.elapsed() < TIMEOUT => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let output = read_scutil_output(child.stdout.take()?)?;
    Some(parse_mac_proxy(&output))
}

/// Parse the plist-like output of `scutil --proxy`; unknown keys and values are ignored.
#[cfg(any(target_os = "macos", test))]
fn parse_mac_proxy(output: &str) -> MacProxy {
    fn value(line: &str) -> Option<&str> {
        let (_, value) = line.split_once(':')?;
        bare_value(value)
    }
    fn bare_value(text: &str) -> Option<&str> {
        let value = text.trim();
        if value.len() > 1 && value.starts_with('"') && value.ends_with('"') {
            Some(&value[1..value.len() - 1])
        } else {
            (!value.is_empty()).then_some(value)
        }
    }
    fn enabled(output: &str, key: &str) -> bool {
        output.lines().any(|line| line.trim().strip_prefix(key).and_then(|rest| rest.trim().strip_prefix(':')).is_some_and(|rest| rest.trim() == "1"))
    }
    fn address(output: &str, enabled_key: &str, host_key: &str, port_key: &str) -> Option<String> {
        if !enabled(output, enabled_key) {
            return None;
        }
        let host = output
            .lines()
            .map(str::trim)
            .find_map(|line| line.strip_prefix(host_key).filter(|rest| rest.trim_start().starts_with(':')).and_then(|_| value(line)))?;
        let port = output.lines().find_map(|line| {
            let line = line.trim();
            let (key, value) = line.split_once(':')?;
            (key.trim() == port_key).then(|| value.trim().parse::<u16>().ok()).flatten()
        })?;
        (!host.is_empty()).then(|| format!("{host}:{port}"))
    }
    let mut exceptions = Vec::new();
    let mut in_exceptions = false;
    for line in output.lines() {
        let line = line.trim();
        if line.starts_with("ExceptionsList") && line.contains(':') {
            in_exceptions = line.trim_end().ends_with('{');
            continue;
        }
        if in_exceptions {
            if line.starts_with('}') {
                in_exceptions = false;
            } else if let Some(value) = bare_value(match line.split_once(':') {
                Some((index, rest)) if index.trim().parse::<u32>().is_ok() => rest,
                _ => line,
            }) && (value == "*"
                || (value.starts_with('.') && value.len() > 1)
                || value.strip_prefix("*.").is_some_and(|suffix| !suffix.is_empty() && !suffix.contains(['*', '/', ':', ' ']))
                || (!value.contains(['*', '/', ':', ' ']) && value != "<local>"))
            {
                exceptions.push(value.to_owned());
            }
        }
    }
    MacProxy {
        http: address(output, "HTTPEnable", "HTTPProxy", "HTTPPort"),
        secure: address(output, "HTTPSEnable", "HTTPSProxy", "HTTPSPort"),
        exceptions,
    }
}

/// HTTPS GET for the update check (docs/updates.md): certificates from the operating system, a
/// 15 s limit, at most 1 MB (8 MB for a page of [`RELEASE_LIST`]), and no headers beyond what
/// GitHub requires (a User-Agent without the version or anything about this machine, and the
/// API's media type).
pub fn get(url: &str) -> Result<Vec<u8>, FetchError> {
    let mut response = call(url, std::time::Duration::from_secs(15))?;
    response.body_mut().with_config().limit(get_limit(url)).read_to_vec().map_err(|e| FetchError::Failed(e.to_string()))
}

/// HTTPS download of an update package to `to` (docs/updates.md), reporting progress; stops when
/// `progress` returns false. The caller verifies the file.
pub fn download(url: &str, to: &std::path::Path, progress: &dyn Fn(u64, Option<u64>) -> bool) -> Result<(), FetchError> {
    use std::io::{Read, Write};
    let fail = |e: String| FetchError::Failed(e);
    let mut response = call(url, std::time::Duration::from_secs(30 * 60))?;
    let total = response.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok());
    if !progress(0, total) {
        return Err(fail("cancelled".into()));
    }
    let mut body = response.body_mut().with_config().limit(MAX_PACKAGE).reader();
    let mut file = std::fs::File::create(to).map_err(|e| fail(format!("{}: {e}", to.display())))?;
    let mut buf = vec![0u8; 1 << 16];
    let mut done = 0u64;
    loop {
        let n = body.read(&mut buf).map_err(|e| fail(e.to_string()))?;
        if n == 0 {
            break;
        }
        done += n as u64;
        if !progress(done, total) {
            return Err(fail("cancelled".into()));
        }
        file.write_all(buf.get(..n).unwrap_or_default()).map_err(|e| fail(format!("{}: {e}", to.display())))?;
    }
    file.sync_all().map_err(|e| fail(format!("{}: {e}", to.display())))?;
    Ok(())
}

/// One GET to GitHub: a 200 answer, or why not (rate limits included).
fn call(url: &str, timeout: std::time::Duration) -> Result<ureq::http::Response<ureq::Body>, FetchError> {
    use std::time::Duration;
    let tls = ureq::tls::TlsConfig::builder()
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .unversioned_rustls_crypto_provider(std::sync::Arc::new(rustls::crypto::ring::default_provider()))
        .build();
    #[allow(unused_mut)]
    let mut builder = ureq::Agent::config_builder()
        .tls_config(tls)
        .https_only(true)
        .http_status_as_error(false)
        .timeout_global(Some(timeout))
        .timeout_connect(Some(Duration::from_secs(5)))
        .user_agent("SolidCraft-update-check")
        .max_redirects(3);
    // Environment proxies win. On macOS a GUI app inherits no shell variables, so fall back to
    // the system configuration that the preferences panel shows.
    #[cfg(target_os = "macos")]
    {
        if ureq::Proxy::try_from_env().is_none()
            && let Some(proxy) = mac_proxy().and_then(|proxy| proxy.to_ureq())
        {
            builder = builder.proxy(Some(proxy));
        }
    }
    let agent: ureq::Agent = builder.build().into();
    let response = agent
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .call()
        .map_err(|e| FetchError::Failed(e.to_string()))?;
    let status = response.status().as_u16();
    let header = |k: &str| response.headers().get(k).and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse::<u64>().ok());
    if status == 429 || (status == 403 && (header("x-ratelimit-remaining") == Some(0) || header("retry-after").is_some())) {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let retry_after_s = header("retry-after").or_else(|| header("x-ratelimit-reset").map(|reset| reset.saturating_sub(now))).unwrap_or(3600);
        return Err(FetchError::RateLimited { retry_after_s });
    }
    if status != 200 {
        return Err(FetchError::Failed(format!("GitHub answered HTTP {status}")));
    }
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_http_https_and_indexed_exceptions_from_scutil() {
        let output = "<dictionary> {\n  ExceptionsList : {\n    0 : localhost\n    1 : \".internal.example\"\n    2 : \"*.corp.example\"\n  }\n  HTTPEnable : 1\n  HTTPPort : 8079\n  HTTPProxy : \"proxy.example\"\n  HTTPSEnable : 1\n  HTTPSPort : 8080\n  HTTPSProxy : \"secure.example\"\n  SOCKSEnable : 1\n  SOCKSPort : 7893\n  SOCKSProxy : \"192.168.8.119\"\n}";
        assert_eq!(
            parse_mac_proxy(output),
            MacProxy {
                http: Some("proxy.example:8079".into()),
                secure: Some("secure.example:8080".into()),
                exceptions: vec!["localhost".into(), ".internal.example".into(), "*.corp.example".into()],
            }
        );
        assert_eq!(
            parse_mac_proxy("<dictionary> {\n  ExceptionsList : {\n    \"localhost\"\n    \"<local>\"\n  }\n}"),
            MacProxy { exceptions: vec!["localhost".into()], ..MacProxy::default() }
        );
    }

    #[test]
    fn ignores_socks_only_and_unquoted_proxies() {
        let output = "<dictionary> {\n  FTPPassive : 1\n  HTTPEnable : 0\n  HTTPSEnable : 0\n  SOCKSEnable : 1\n  SOCKSPort : 7893\n  SOCKSProxy : 192.168.8.119\n}";
        assert_eq!(parse_mac_proxy(output), MacProxy::default());
        let output = "<dictionary> {\n  HTTPEnable : 1\n  HTTPPort : 8079\n  HTTPProxy : proxy.example\n}";
        assert_eq!(parse_mac_proxy(output), MacProxy { http: Some("proxy.example:8079".into()), ..MacProxy::default() });
        let output = "<dictionary> {\n  ExceptionsList : {\n    0 : \"*.corp.example\"\n    1 : \"bad*host\"\n  }\n}";
        assert_eq!(parse_mac_proxy(output).exceptions, vec!["*.corp.example".to_owned()]);
    }

    #[test]
    fn rejects_truncated_scutil_output() {
        let valid = "x".repeat(4096);
        assert_eq!(read_scutil_output(valid.as_bytes()).as_deref(), Some(valid.as_str()));
        assert_eq!(read_scutil_output("x".repeat(4097).as_bytes()), None);
    }

    #[test]
    fn ignores_disabled_and_malformed_proxies() {
        let output = "<dictionary> {\n  HTTPEnable : 0\n  HTTPPort : 8079\n  HTTPProxy : \"proxy.example\"\n  SOCKSEnable : 1\n  SOCKSPort : 99999\n  SOCKSProxy : \"192.168.8.119\"\n}";
        let parsed = parse_mac_proxy(output);
        assert_eq!(parsed.http, None);
        assert_eq!(parsed.secure, None);
        assert_eq!(parsed.exceptions, Vec::<String>::new());
    }
}
