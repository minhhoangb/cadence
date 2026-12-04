use html5ever::tokenizer::{
    states::RawKind, BufferQueue, CharacterTokens, EndTag, StartTag, TagToken, Token, TokenSink,
    TokenSinkResult, Tokenizer, TokenizerOpts,
};
use reqwest::Url;
use std::{
    cell::{Cell, RefCell},
    io::Read,
    time::Duration,
};

const MAX_HTML: usize = 1024 * 1024;

#[derive(Default, serde::Serialize)]
pub struct Metadata {
    title: String,
    description: String,
    image: String,
}

fn web_url(value: &str) -> Result<Url, String> {
    if value.len() > 4096 {
        return Err("The URL is too long.".into());
    }
    let url = Url::parse(value.trim()).map_err(|_| "Invalid URL.")?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("Only HTTP(S) URLs without credentials are supported.".into());
    }
    Ok(url)
}

#[derive(Default)]
struct MetaSink {
    values: RefCell<std::collections::HashMap<String, String>>,
    in_title: Cell<bool>,
    title: RefCell<String>,
}

impl TokenSink for MetaSink {
    type Handle = ();
    fn process_token(&self, token: Token, _: u64) -> TokenSinkResult<()> {
        match token {
            TagToken(tag) if tag.kind == StartTag => {
                let name = tag.name.as_ref();
                if name == "title" {
                    self.in_title.set(true);
                    return TokenSinkResult::RawData(RawKind::Rcdata);
                }
                if name == "script" {
                    return TokenSinkResult::RawData(RawKind::ScriptData);
                }
                if matches!(name, "style" | "textarea" | "xmp" | "iframe" | "noscript") {
                    return TokenSinkResult::RawData(RawKind::Rawtext);
                }
                if name == "meta" {
                    let attr = |key: &str| {
                        tag.attrs
                            .iter()
                            .find(|a| a.name.local.as_ref() == key)
                            .map(|a| a.value.to_string())
                    };
                    if let (Some(key), Some(value)) =
                        (attr("property").or_else(|| attr("name")), attr("content"))
                    {
                        self.values
                            .borrow_mut()
                            .entry(key.to_ascii_lowercase())
                            .or_insert(value);
                    }
                }
            }
            TagToken(tag) if tag.kind == EndTag && tag.name.as_ref() == "title" => {
                self.in_title.set(false)
            }
            CharacterTokens(value) if self.in_title.get() => {
                self.title.borrow_mut().push_str(&value)
            }
            _ => {}
        }
        TokenSinkResult::Continue
    }
}

fn clean(value: &str, max: usize) -> String {
    let mut units = 0;
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take_while(|character| {
            units += character.len_utf16();
            units <= max
        })
        .collect()
}

fn parse_metadata(html: &str, url: &Url) -> Metadata {
    let input = BufferQueue::default();
    input.push_back(html.into());
    let tokenizer = Tokenizer::new(MetaSink::default(), TokenizerOpts::default());
    let _ = tokenizer.feed(&input);
    tokenizer.end();
    let values = tokenizer.sink.values.borrow();
    let get = |keys: &[&str]| {
        keys.iter()
            .find_map(|key| values.get(*key).filter(|value| !value.trim().is_empty()))
            .cloned()
            .unwrap_or_default()
    };
    let title = get(&["og:title", "twitter:title"]);
    let image = get(&["og:image", "twitter:image"]);
    let fallback_title = tokenizer.sink.title.borrow();
    Metadata {
        title: clean(
            if title.is_empty() {
                &fallback_title
            } else {
                &title
            },
            300,
        ),
        description: clean(
            &get(&["og:description", "description", "twitter:description"]),
            5000,
        ),
        image: url
            .join(&image)
            .ok()
            .filter(|_| !image.is_empty())
            .and_then(|u| web_url(u.as_str()).ok())
            .map(|u| u.to_string())
            .unwrap_or_default(),
    }
}

fn read_html(reader: impl Read) -> Result<String, String> {
    let mut bytes = Vec::new();
    reader
        .take((MAX_HTML + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| "Could not read the page.")?;
    if bytes.len() > MAX_HTML {
        return Err("The page is too large to fetch metadata. Enter a title manually.".into());
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[tauri::command]
pub async fn notebook_metadata(url: String) -> Result<Metadata, String> {
    let url = web_url(&url)?;
    tauri::async_runtime::spawn_blocking(move || fetch_metadata(url))
        .await
        .map_err(|_| "Could not complete the metadata request.")?
}

fn youtube_endpoint(url: &Url) -> Option<Url> {
    if !matches!(
        url.host_str(),
        Some("youtube.com" | "www.youtube.com" | "m.youtube.com" | "youtu.be")
    ) {
        return None;
    }
    let mut endpoint = Url::parse("https://www.youtube.com/oembed").ok()?;
    endpoint
        .query_pairs_mut()
        .append_pair("format", "json")
        .append_pair("url", url.as_str());
    Some(endpoint)
}

fn parse_oembed(json: &str) -> Result<Metadata, String> {
    #[derive(serde::Deserialize)]
    struct Video {
        title: String,
        #[serde(default)]
        thumbnail_url: String,
    }
    let data: Video =
        serde_json::from_str(json).map_err(|_| "YouTube returned invalid metadata.")?;
    Ok(Metadata {
        title: clean(&data.title, 300),
        description: String::new(),
        image: web_url(&data.thumbnail_url)
            .map(|url| url.to_string())
            .unwrap_or_default(),
    })
}

fn fetch_metadata(url: Url) -> Result<Metadata, String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 5 || web_url(attempt.url().as_str()).is_err() {
                attempt.stop()
            } else {
                attempt.follow()
            }
        }))
        .user_agent("Cadence/0.1 link-preview")
        .build()
        .map_err(|_| "Could not establish a connection.")?;
    if let Some(endpoint) = youtube_endpoint(&url) {
        if let Ok(response) = client
            .get(endpoint)
            .send()
            .and_then(|r| r.error_for_status())
        {
            if let Ok(body) = read_html(response) {
                if let Ok(metadata) = parse_oembed(&body) {
                    if !metadata.title.is_empty() {
                        return Ok(metadata);
                    }
                }
            }
        }
    }
    let response = client
        .get(url)
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|_| "Could not fetch page information. Enter a title manually.")?;
    let final_url = response.url().clone();
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !content_type.is_empty()
        && !content_type.contains("text/html")
        && !content_type.contains("application/xhtml+xml")
    {
        return Err("This URL does not return HTML. Enter a title manually.".into());
    }
    if response
        .content_length()
        .is_some_and(|length| length > MAX_HTML as u64)
    {
        return Err("The page is too large to fetch metadata.".into());
    }
    let metadata = parse_metadata(&read_html(response)?, &final_url);
    if metadata.title.is_empty() && metadata.description.is_empty() && metadata.image.is_empty() {
        return Err("No metadata is available. Enter a title manually.".into());
    }
    Ok(metadata)
}

#[cfg(any(target_os = "windows", test))]
fn chrome_launch(url: &Url) -> (&'static str, String) {
    // Windows consumes backslashes before a closing argument quote in pairs.
    let trailing = url
        .as_str()
        .chars()
        .rev()
        .take_while(|c| *c == '\\')
        .count();
    (
        "chrome.exe",
        format!("--new-tab \"{}{}\"", url.as_str(), "\\".repeat(trailing)),
    )
}

#[tauri::command]
pub async fn notebook_open_url(url: String) -> Result<(), String> {
    let url = web_url(&url)?;
    #[cfg(target_os = "windows")]
    {
        // ShellExecute resolves Chrome's App Paths registration; no command shell is involved.
        #[link(name = "shell32")]
        extern "system" {
            fn ShellExecuteW(
                hwnd: *mut std::ffi::c_void,
                operation: *const u16,
                file: *const u16,
                parameters: *const u16,
                directory: *const u16,
                show: i32,
            ) -> isize;
        }
        let operation: Vec<u16> = "open\0".encode_utf16().collect();
        let (chrome, arguments) = chrome_launch(&url);
        let target: Vec<u16> = chrome.encode_utf16().chain(Some(0)).collect();
        let parameters: Vec<u16> = arguments.encode_utf16().chain(Some(0)).collect();
        let result = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                operation.as_ptr(),
                target.as_ptr(),
                parameters.as_ptr(),
                std::ptr::null(),
                1,
            )
        };
        if result <= 32 {
            return Err("Could not open Chrome. Make sure Google Chrome is installed.".into());
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let mut command = if cfg!(target_os = "macos") {
            let mut command = std::process::Command::new("open");
            command.args(["-a", "Google Chrome", "--args"]);
            command
        } else {
            std::process::Command::new("google-chrome")
        };
        command
            .args(["--new-tab", url.as_str()])
            .spawn()
            .map_err(|_| "Could not open Chrome. Make sure Google Chrome is installed.")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chrome_receives_a_new_tab_and_a_quoted_web_url() {
        let (target, parameters) =
            chrome_launch(&web_url("https://youtube.com/watch?v=abc&list=xyz").unwrap());
        assert_eq!(target, "chrome.exe");
        assert_eq!(
            parameters,
            "--new-tab \"https://youtube.com/watch?v=abc&list=xyz\""
        );
        let (_, encoded) = chrome_launch(&web_url("https://example.com/\" --incognito").unwrap());
        assert!(!encoded.contains("/\" --incognito"));
        assert_eq!(encoded.matches('"').count(), 2);
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn chrome_url_preserves_terminal_backslashes() {
        #[link(name = "shell32")]
        extern "system" {
            fn CommandLineToArgvW(command: *const u16, count: *mut i32) -> *mut *mut u16;
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn LocalFree(memory: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
        }
        for address in [
            "https://example.com/?key=\\",
            "https://example.com/?key=\\\\",
            "https://example.com/#key=\\",
        ] {
            let url = web_url(address).unwrap();
            let (chrome, parameters) = chrome_launch(&url);
            let command: Vec<u16> = format!("{chrome} {parameters}")
                .encode_utf16()
                .chain(Some(0))
                .collect();
            let mut count = 0;
            unsafe {
                let arguments = CommandLineToArgvW(command.as_ptr(), &mut count);
                assert!(!arguments.is_null());
                assert_eq!(count, 3);
                let target = *arguments.add(2);
                let mut length = 0;
                while *target.add(length) != 0 {
                    length += 1;
                }
                let actual = String::from_utf16_lossy(std::slice::from_raw_parts(target, length));
                LocalFree(arguments.cast());
                assert_eq!(
                    actual,
                    url.as_str(),
                    "Chrome must receive the complete URL unchanged"
                );
            }
        }
    }

    #[test]
    #[ignore = "live network smoke test; run explicitly"]
    fn live_public_metadata() {
        for address in [
            "https://doc.rust-lang.org/book/",
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
        ] {
            let metadata = fetch_metadata(web_url(address).unwrap()).unwrap();
            assert!(!metadata.title.is_empty());
            println!(
                "{address}: title={}, image={}",
                metadata.title,
                !metadata.image.is_empty()
            );
        }
    }

    #[test]
    fn only_web_urls_without_credentials_can_be_opened() {
        assert!(web_url("https://example.com/article").is_ok());
        for value in [
            "file:///secret",
            "javascript:alert(1)",
            "https://a:b@example.com",
            "bad",
        ] {
            assert!(web_url(value).is_err(), "{value}");
        }
    }

    #[test]
    fn metadata_prefers_open_graph_decodes_entities_and_resolves_images() {
        let url = web_url("https://example.com/posts/one").unwrap();
        let data = parse_metadata(
            r#"<title>Fallback &amp; title</title><meta name='description' content='Fallback'><meta content='Real &amp; useful' property='og:title'><meta property='og:description' content='Learn &quot;Rust&quot;'><meta property='og:image' content='../cover.png'>"#,
            &url,
        );
        assert_eq!(data.title, "Real & useful");
        assert_eq!(data.description, "Learn \"Rust\"");
        assert_eq!(data.image, "https://example.com/cover.png");
    }

    #[test]
    fn unsafe_images_scripts_and_body_do_not_become_metadata() {
        let url = web_url("https://example.com/").unwrap();
        let data = parse_metadata("<script>const x = '<meta property=og:title content=Fake>';</script><title>A &amp; B</title><meta property=og:image content=javascript:bad><body>Not a summary</body>", &url);
        assert_eq!(data.title, "A & B");
        assert_eq!(data.description, "");
        assert_eq!(data.image, "");
    }

    #[test]
    fn large_documents_are_rejected_without_reading_unbounded_bytes() {
        assert!(read_html(std::io::Cursor::new(vec![b'a'; MAX_HTML + 1])).is_err());
        assert_eq!(
            read_html(std::io::Cursor::new(b"<title>Hello</title>")).unwrap(),
            "<title>Hello</title>"
        );
    }

    #[test]
    fn youtube_oembed_is_used_only_for_supported_video_hosts() {
        let url = web_url("https://youtu.be/abc123").unwrap();
        let endpoint = youtube_endpoint(&url).unwrap();
        assert_eq!(endpoint.host_str(), Some("www.youtube.com"));
        assert!(endpoint
            .query_pairs()
            .any(|(key, value)| key == "url" && value == "https://youtu.be/abc123"));
        assert!(
            youtube_endpoint(&web_url("https://youtube.com.evil.test/video").unwrap()).is_none()
        );
        let data = parse_oembed(r#"{"title":"Ownership & borrowing","thumbnail_url":"https://i.ytimg.com/vi/abc/hqdefault.jpg","html":"<iframe src='javascript:bad'></iframe>"}"#).unwrap();
        assert_eq!(data.title, "Ownership & borrowing");
        assert_eq!(data.image, "https://i.ytimg.com/vi/abc/hqdefault.jpg");
        assert_eq!(data.description, "");
    }

    #[test]
    fn metadata_fits_frontend_utf16_limits() {
        assert_eq!(clean(&"🦀".repeat(300), 300).encode_utf16().count(), 300);
    }
}
