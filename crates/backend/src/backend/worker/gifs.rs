//! GIF search, previews, and sending.

use super::*;

/// A GIPHY request or GIF thumbnail download must finish within this time.
pub(super) const GIF_TIMEOUT: Duration = Duration::from_secs(30);

pub(super) fn percent_encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// A search result with its still and animated renditions.
pub(super) type GifResult = (Gif, Option<String>, Option<(String, &'static str)>);

/// Searches GIPHY and downloads result stills. Animated previews are fetched
/// when their tiles first show. Empty queries list trending GIFs.
pub(super) fn search_gifs(
    locale: crate::i18n::Locale,
    query: &str,
    key: &str,
    dir: &Path,
    offset: usize,
) -> Result<GifPage, GifError> {
    let plain = |message: String| GifError {
        message,
        bad_key: false,
    };
    if key.is_empty() {
        return Err(GifError {
            message: crate::i18n::gettext(locale, "GIF search needs a GIPHY API key.").into_owned(),
            bad_key: true,
        });
    }
    let url = if query.trim().is_empty() {
        format!(
            "https://api.giphy.com/v1/gifs/trending?api_key={key}&limit=24&offset={offset}&rating=pg-13"
        )
    } else {
        format!(
            "https://api.giphy.com/v1/gifs/search?api_key={key}&q={}&limit=24&offset={offset}&rating=pg-13",
            percent_encode(query.trim())
        )
    };
    let body = match crate::proxy::agent()
        .get(&url)
        .config()
        .timeout_global(Some(GIF_TIMEOUT))
        .build()
        .call()
    {
        Ok(mut response) => response.body_mut().read_to_string().map_err(|error| {
            plain(
                crate::i18n::gettext(locale, "GIPHY request failed: {error}")
                    .replace("{error}", &error.to_string()),
            )
        })?,
        // Treat 401 and 403 as API-key failures for the picker.
        Err(ureq::Error::StatusCode(code @ (401 | 403))) => {
            return Err(GifError {
                message: crate::i18n::gettext(locale, "GIPHY rejected the API key (error {code}).")
                    .replace("{code}", &code.to_string()),
                bad_key: true,
            });
        }
        Err(error) => {
            return Err(plain(
                crate::i18n::gettext(locale, "GIPHY request failed: {error}")
                    .replace("{error}", &error.to_string()),
            ));
        }
    };
    let json: serde_json::Value = serde_json::from_str(&body).map_err(|error| {
        plain(
            crate::i18n::gettext(locale, "Invalid GIPHY response: {error}")
                .replace("{error}", &error.to_string()),
        )
    })?;
    if let Some(message) = json["meta"]["msg"].as_str()
        && let Some(status) = json["meta"]["status"]
            .as_u64()
            .filter(|status| *status >= 400)
    {
        return Err(GifError {
            message: crate::i18n::gettext(locale, "GIPHY: {message}").replace("{message}", message),
            bad_key: status == 401 || status == 403,
        });
    }
    let data = json["data"]
        .as_array()
        .ok_or_else(|| plain("GIPHY response contained no results".to_owned()))?;
    std::fs::create_dir_all(dir).map_err(|error| plain(error.to_string()))?;
    let mut gifs: Vec<GifResult> = data
        .iter()
        .filter_map(|item| {
            let id = item["id"].as_str()?.to_owned();
            let images = &item["images"];
            let pick = |names: &[&str], field: &str| {
                names
                    .iter()
                    .find_map(|name| images[*name][field].as_str().map(str::to_owned))
            };
            let mp4 = pick(&["fixed_width", "downsized_small", "original"], "mp4")?;
            let still = pick(
                &[
                    "fixed_width_small_still",
                    "fixed_width_still",
                    "original_still",
                ],
                "url",
            );
            // A small WebP preview decodes in-process; an MP4 is the fallback.
            let animated = gif_rendition(images);
            let animated_source = animated
                .as_ref()
                .map(|(url, extension)| (url.clone(), (*extension).to_owned()));
            let number = |name: &str| {
                images["fixed_width"][name]
                    .as_str()
                    .and_then(|value| value.parse::<u32>().ok())
                    .unwrap_or(200)
            };
            Some((
                Gif {
                    id,
                    still: None,
                    animated: None,
                    animated_source,
                    mp4,
                    width: number("width"),
                    height: number("height"),
                },
                still,
                animated,
            ))
        })
        .collect();
    std::thread::scope(|scope| {
        for (gif, still, animated) in &mut gifs {
            let still_path = still.as_ref().map(|_| gif_path(dir, &gif.id, "jpg"));
            let animated_path = animated
                .as_ref()
                .map(|(_, extension)| gif_path(dir, &gif.id, extension));
            if let Some(path) = &still_path
                && path.exists()
            {
                gif.still = Some(path.clone());
            }
            if let Some(path) = &animated_path
                && path.exists()
            {
                gif.animated = Some(path.clone());
            }
            if still.is_none() || gif.still.is_some() {
                continue;
            }
            let still = still.take();
            let still_slot = &mut gif.still;
            scope.spawn(move || {
                if let Some(url) = still
                    && let Some(path) = still_path
                {
                    *still_slot = fetch_gif(&url, &path);
                }
            });
        }
    });
    Ok(GifPage {
        gifs: gifs.into_iter().map(|(gif, _, _)| gif).collect(),
        next_offset: gif_next_offset(
            query,
            offset,
            data.len(),
            json["pagination"]["total_count"].as_u64(),
        ),
    })
}

/// Where one GIF result's rendition lives in the search cache.
pub(super) fn gif_path(dir: &Path, id: &str, extension: &str) -> PathBuf {
    dir.join(format!("{}.{}", sanitize(id), safe_extension(extension)))
}

/// The animated rendition for a result tile: a small WebP, else an MP4.
pub(super) fn gif_rendition(images: &serde_json::Value) -> Option<(String, &'static str)> {
    let pick = |names: &[&str], field: &str| {
        names
            .iter()
            .find_map(|name| images[*name][field].as_str().map(str::to_owned))
    };
    pick(&["fixed_width_small", "fixed_width"], "webp")
        .map(|url| (url, "webp"))
        .or_else(|| pick(&["fixed_width_small", "fixed_width"], "mp4").map(|url| (url, "mp4")))
}

/// Downloads one GIF thumbnail, returning its path once written.
pub(super) fn fetch_gif(url: &str, path: &Path) -> Option<PathBuf> {
    let bytes = crate::proxy::agent()
        .get(url)
        .config()
        .timeout_global(Some(GIF_TIMEOUT))
        .build()
        .call()
        .and_then(|mut response| response.body_mut().read_to_vec())
        .ok()?;
    store_gif(path, &bytes)
}

/// Stores a downloaded GIF thumbnail only after all of its bytes are on disk.
pub(super) fn store_gif(path: &Path, bytes: &[u8]) -> Option<PathBuf> {
    let temporary = temporary_attachment_path(path);
    let _staged = Staged(temporary.clone());
    std::fs::write(&temporary, bytes).ok()?;
    // A file already at the cache path came from another completed fetch.
    if std::fs::rename(&temporary, path).is_err() && !path.is_file() {
        return None;
    }
    Some(path.to_path_buf())
}

/// API offsets count raw entries, including any without a playable rendition.
pub(super) fn gif_next_offset(
    query: &str,
    offset: usize,
    count: usize,
    total: Option<u64>,
) -> Option<usize> {
    let next = offset.checked_add(count)?;
    let max = if query.trim().is_empty() { 499 } else { 4999 };
    (count > 0 && next <= max && total.map_or(count >= 24, |total| (next as u64) < total))
        .then_some(next)
}

impl Worker {
    /// Dispatches a selected GIF with its explicit quote and returns both on refusal.
    pub(super) fn send_gif(
        &mut self,
        chat: ChatId,
        gif: Gif,
        quoting: Option<crate::model::ReplyTarget>,
    ) {
        let quote = match self.quote_target(&chat, quoting.as_ref()) {
            Ok(quote) => quote,
            Err(reason) => {
                self.refuse(chat, quoting, Unsent::Gif, reason);
                return;
            }
        };
        let Some(client) = self.connected_client() else {
            self.refuse(chat, quoting, Unsent::Gif, Refusal::Offline);
            return;
        };
        let commands = self.commands.clone();
        let dir = self.dirs.media_cache_dir();
        let me = self.me();
        let locale = self.locale;

        tokio::spawn(async move {
            let outcome = async {
                let url = gif.mp4.clone();
                let bytes = tokio::task::spawn_blocking(move || {
                    crate::proxy::agent()
                        .get(&url)
                        .call()
                        .and_then(|mut response| response.body_mut().read_to_vec())
                        .map_err(|error| error.to_string())
                })
                .await
                .map_err(|error| error.to_string())??;
                let mut prepared =
                    prepare_media(&client, bytes, "video/mp4", None, true, None).await?;
                if let Content::Video { media, .. } = &mut prepared.content {
                    media.width = Some(gif.width);
                    media.height = Some(gif.height);
                }
                if let Some(video) = prepared.message.video_message.as_option_mut() {
                    video.width = Some(gif.width);
                    video.height = Some(gif.height);
                }
                quoted_outbound(&client, &chat, &me, &dir, prepared, None, Vec::new(), quote).await
            }
            .await;
            match outcome {
                Ok((row, raw)) => {
                    let _ = commands.send(Command::Outbound {
                        chat,
                        row: Box::new(row),
                        raw,
                        turn: None,
                    });
                }
                Err(error) => {
                    let _ = commands.send(Command::Sent {
                        chat,
                        id: String::new(),
                        error: Some(
                            crate::i18n::gettext(locale, "Could not send the GIF: {error}")
                                .replace("{error}", &failure_text(locale, &error.to_string())),
                        ),
                    });
                }
            }
        });
    }
}

impl Worker {
    /// Searches GIPHY, or lists trending results for an empty query, off the worker.
    pub(super) fn start_gif_search(&self, query: String, key: String, offset: usize, request: u64) {
        let commands = self.commands.clone();
        let dir = self.dirs.cache.join("gifs");
        let locale = self.locale;

        tokio::task::spawn_blocking(move || {
            let results = search_gifs(locale, &query, &key, &dir, offset);
            let _ = commands.send(Command::GifResults {
                query,
                offset,
                request,
                results,
            });
        });
    }

    /// Downloads one GIF result's animated preview, unless it is already cached.
    pub(super) fn fetch_gif_animation(&self, id: String, url: String, extension: String) {
        let commands = self.commands.clone();
        let dir = self.dirs.cache.join("gifs");
        tokio::task::spawn_blocking(move || {
            let _ = std::fs::create_dir_all(&dir);
            let path = gif_path(&dir, &id, &extension);
            let path = if path.exists() {
                Some(path)
            } else {
                fetch_gif(&url, &path)
            };
            let _ = commands.send(Command::GifAnimated { id, path });
        });
    }
}
