//! RTMP URL and stream key handling.
//!
//! Accepts a full URL (`rtmp://server/app/streamkey`) or a base URL plus a key
//! (`rtmp://live.twitch.tv/app/` + `live_xxx`).

#[derive(Debug, Clone, PartialEq)]
pub struct RtmpUrl {
    pub host: String,
    pub port: u16,
    pub app: String,
    pub stream_key: String,
    pub tc_url: String,
    pub authority: String,
}

pub fn parse_rtmp_url(url: &str, key: &str) -> Result<RtmpUrl, String> {
    let u = url.trim();
    if u.is_empty() {
        return Err("Stream URL is empty".into());
    }
    let rest = u
        .strip_prefix("rtmp://")
        .ok_or_else(|| "Stream URL must start with rtmp://".to_string())?;
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i + 1..]),
        None => (rest, ""),
    };
    if authority.is_empty() {
        return Err("Stream URL has no server name".into());
    }

    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) && !h.is_empty() => {
            let port: u16 = p.parse().map_err(|_| "Stream URL port is not valid".to_string())?;
            (h.to_string(), port)
        }
        _ => (authority.to_string(), 1935),
    };

    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let key = key.trim();
    let (app, stream_key) = match segments.len() {
        0 => ("".to_string(), key.to_string()),
        1 => {
            if key.is_empty() {
                return Err("Stream key is empty".into());
            }
            (segments[0].to_string(), key.to_string())
        }
        _ => {
            let app = segments[0].to_string();
            let rest_key = segments[1..].join("/");
            if key.is_empty() {
                (app, rest_key)
            } else {
                (app, format!("{}/{}", rest_key, key))
            }
        }
    };
    if app.is_empty() {
        return Err("Stream URL has no app name (example: rtmp://server/live/KEY)".into());
    }
    if stream_key.is_empty() {
        return Err("Stream key is empty".into());
    }

    let tc_url = format!("rtmp://{}/{}", authority, app);
    Ok(RtmpUrl {
        host,
        port,
        app,
        stream_key,
        tc_url,
        authority: authority.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn twitch_full_url() {
        let r = parse_rtmp_url("rtmp://live.twitch.tv/app/live_abc123", "").unwrap();
        assert_eq!(r.host, "live.twitch.tv");
        assert_eq!(r.port, 1935);
        assert_eq!(r.app, "app");
        assert_eq!(r.stream_key, "live_abc123");
        assert_eq!(r.tc_url, "rtmp://live.twitch.tv/app");
    }

    #[test]
    fn youtube_base_plus_key() {
        let r = parse_rtmp_url("rtmp://a.rtmp.youtube.com/live2/", "abcd-efgh").unwrap();
        assert_eq!(r.app, "live2");
        assert_eq!(r.stream_key, "abcd-efgh");
    }

    #[test]
    fn base_without_slash_plus_key() {
        let r = parse_rtmp_url("rtmp://live.twitch.tv/app", "live_xyz").unwrap();
        assert_eq!(r.app, "app");
        assert_eq!(r.stream_key, "live_xyz");
    }

    #[test]
    fn local_mediamtx_with_port() {
        let r = parse_rtmp_url("rtmp://10.0.0.5:1935/live/test", "").unwrap();
        assert_eq!(r.host, "10.0.0.5");
        assert_eq!(r.port, 1935);
        assert_eq!(r.app, "live");
        assert_eq!(r.stream_key, "test");
    }

    #[test]
    fn key_appended_to_existing_path() {
        let r = parse_rtmp_url("rtmp://host/live/channel", "secret").unwrap();
        assert_eq!(r.stream_key, "channel/secret");
    }

    #[test]
    fn rejects_bad_urls() {
        assert!(parse_rtmp_url("", "k").is_err());
        assert!(parse_rtmp_url("http://x/app/k", "").is_err());
        assert!(parse_rtmp_url("rtmp://host/app", "").is_err());
        assert!(parse_rtmp_url("rtmp://host", "k").is_err());
    }
}
