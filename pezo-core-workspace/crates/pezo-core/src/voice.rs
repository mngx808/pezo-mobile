use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;
use tracing::{info, warn};
use uuid::Uuid;

use crate::config::PezoConfig;
use crate::error::{PezoError, Result};

const EDGE_TRUSTED_CLIENT_TOKEN: &str = "6A5AA1D4EAFF4E9FB37E23D68491D6F4";
const EDGE_SEC_MS_GEC_VERSION: &str = "1-143.0.3650.75";
const EDGE_WS_BASE: &str =
    "wss://speech.platform.bing.com/consumer/speech/synthesize/readaloud/edge/v1";

pub const DEFAULT_AR_EG_FEMALE_VOICE: &str = "ar-EG-SalmaNeural";
pub const DEFAULT_AR_EG_MALE_VOICE: &str = "ar-EG-ShakirNeural";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceProvider {
    EdgeNeural,
    GeminiTts,
    GeminiStt,
    GroqWhisper,
}

impl std::fmt::Display for VoiceProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VoiceProvider::EdgeNeural => write!(f, "edge_neural"),
            VoiceProvider::GeminiTts => write!(f, "gemini_tts"),
            VoiceProvider::GeminiStt => write!(f, "gemini_stt"),
            VoiceProvider::GroqWhisper => write!(f, "groq_whisper"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TtsRequest {
    pub text: String,
    #[serde(default)]
    pub voice: Option<String>,
    #[serde(default = "default_rate")]
    pub rate: String,
    #[serde(default = "default_pitch")]
    pub pitch: String,
}

fn default_rate() -> String {
    "+0%".to_string()
}

fn default_pitch() -> String {
    "+0Hz".to_string()
}

#[derive(Debug, Clone)]
pub struct TtsResult {
    pub audio_bytes: Vec<u8>,
    pub content_type: String,
    pub provider: VoiceProvider,
    pub voice: String,
    pub fallback_used: bool,
}

#[derive(Debug, Clone)]
pub struct SttRequest {
    pub audio_bytes: Vec<u8>,
    pub mime_type: String,
    pub filename: String,
    pub language_hint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SttResult {
    pub text: String,
    pub provider: VoiceProvider,
    pub model: String,
    pub fallback_used: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoiceStatus {
    pub default_tts_voice: String,
    pub edge_neural_enabled: bool,
    pub gemini_voice_configured: bool,
    pub groq_whisper_configured: bool,
    pub supported_default_voices: Vec<String>,
}

/// Lightweight bilingual (Arabic + English) Voice Engine with zero local model bloat:
/// - TTS: Microsoft Edge Neural TTS (`ar-EG-SalmaNeural` / `ar-EG-ShakirNeural`) -> Gemini TTS fallback
/// - STT: Gemini API audio transcription -> Groq Whisper fallback
#[derive(Clone)]
pub struct VoiceEngine {
    http: reqwest::Client,
    edge_ws_base: String,
    default_tts_voice: String,
    gemini_api_key: Option<String>,
    gemini_native_base_url: String,
    gemini_tts_model: String,
    gemini_tts_voice: String,
    gemini_stt_model: String,
    groq_api_key: Option<String>,
    groq_base_url: String,
    groq_whisper_model: String,
    timeout: Duration,
}

impl VoiceEngine {
    pub fn from_config(cfg: &PezoConfig) -> Result<Self> {
        let timeout = Duration::from_secs(cfg.voice.timeout_secs.clamp(10, 120));
        let http = reqwest::Client::builder()
            .timeout(timeout)
            .user_agent(concat!("pezo-core/", env!("CARGO_PKG_VERSION")))
            .build()?;

        Ok(Self {
            http,
            edge_ws_base: EDGE_WS_BASE.to_string(),
            default_tts_voice: cfg.voice.default_tts_voice.clone(),
            gemini_api_key: cfg.gemini.api_key.clone(),
            gemini_native_base_url: cfg.voice.gemini_native_base_url.clone(),
            gemini_tts_model: cfg.voice.gemini_tts_model.clone(),
            gemini_tts_voice: cfg.voice.gemini_tts_voice.clone(),
            gemini_stt_model: cfg.voice.gemini_stt_model.clone(),
            groq_api_key: cfg.voice.groq_api_key.clone(),
            groq_base_url: cfg.voice.groq_base_url.clone(),
            groq_whisper_model: cfg.voice.groq_whisper_model.clone(),
            timeout,
        })
    }

    fn resolve_gemini_key(&self) -> Option<String> {
        self.gemini_api_key
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty())
            .map(str::to_string)
            .or_else(|| {
                std::env::var("GEMINI_API_KEY")
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            })
    }

    fn resolve_groq_key(&self) -> Option<String> {
        self.groq_api_key
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty())
            .map(str::to_string)
            .or_else(|| {
                std::env::var("GROQ_API_KEY")
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            })
    }

    pub fn status(&self) -> VoiceStatus {
        VoiceStatus {
            default_tts_voice: self.default_tts_voice.clone(),
            edge_neural_enabled: true,
            gemini_voice_configured: self.resolve_gemini_key().is_some(),
            groq_whisper_configured: self.resolve_groq_key().is_some(),
            supported_default_voices: vec![
                DEFAULT_AR_EG_FEMALE_VOICE.to_string(),
                DEFAULT_AR_EG_MALE_VOICE.to_string(),
                "en-US-AriaNeural".to_string(),
                "en-US-GuyNeural".to_string(),
            ],
        }
    }

    /// Synthesizes Arabic/English speech using Microsoft Edge Neural TTS with automatic Gemini TTS fallback.
    pub async fn synthesize(&self, req: &TtsRequest) -> Result<TtsResult> {
        let text = req.text.trim();
        if text.is_empty() {
            return Err(PezoError::Voice("TTS text cannot be empty".into()));
        }

        let voice = req
            .voice
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .unwrap_or(&self.default_tts_voice)
            .to_string();

        match self.synthesize_edge_neural(text, &voice, &req.rate, &req.pitch).await {
            Ok(audio_bytes) => {
                info!(provider = "edge_neural", %voice, bytes = audio_bytes.len(), "TTS succeeded");
                Ok(TtsResult {
                    audio_bytes,
                    content_type: "audio/mpeg".to_string(),
                    provider: VoiceProvider::EdgeNeural,
                    voice,
                    fallback_used: false,
                })
            }
            Err(edge_err) => {
                warn!(error = %edge_err, "Edge Neural TTS failed; attempting Gemini TTS fallback");
                match self.synthesize_gemini_tts(text).await {
                    Ok((audio_bytes, content_type)) => {
                        info!(provider = "gemini_tts", bytes = audio_bytes.len(), "Gemini TTS fallback succeeded");
                        Ok(TtsResult {
                            audio_bytes,
                            content_type,
                            provider: VoiceProvider::GeminiTts,
                            voice: self.gemini_tts_voice.clone(),
                            fallback_used: true,
                        })
                    }
                    Err(gemini_err) => Err(PezoError::Voice(format!(
                        "all TTS providers failed: edge_neural=({edge_err}) | gemini_tts=({gemini_err})"
                    ))),
                }
            }
        }
    }

    /// Transcribes bilingual Arabic + English audio via Gemini API with automatic Groq Whisper fallback.
    pub async fn transcribe(&self, req: &SttRequest) -> Result<SttResult> {
        if req.audio_bytes.is_empty() {
            return Err(PezoError::Voice("STT audio payload is empty".into()));
        }

        let mut errors = Vec::new();

        // Primary: Gemini API multimodal audio transcription
        if self.resolve_gemini_key().is_some() {
            match self.transcribe_gemini(req).await {
                Ok(text) => {
                    return Ok(SttResult {
                        text,
                        provider: VoiceProvider::GeminiStt,
                        model: self.gemini_stt_model.clone(),
                        fallback_used: false,
                    });
                }
                Err(err) => {
                    warn!(error = %err, "Gemini STT failed; trying Groq Whisper fallback");
                    errors.push(format!("gemini_stt=({err})"));
                }
            }
        } else {
            errors.push("gemini_stt=(GEMINI_API_KEY not configured)".to_string());
        }

        // Fallback: Groq Whisper (`whisper-large-v3-turbo`)
        if self.resolve_groq_key().is_some() {
            match self.transcribe_groq_whisper(req).await {
                Ok(text) => {
                    return Ok(SttResult {
                        text,
                        provider: VoiceProvider::GroqWhisper,
                        model: self.groq_whisper_model.clone(),
                        fallback_used: true,
                    });
                }
                Err(err) => {
                    errors.push(format!("groq_whisper=({err})"));
                }
            }
        } else {
            errors.push("groq_whisper=(GROQ_API_KEY not configured)".to_string());
        }

        Err(PezoError::Voice(format!(
            "all STT providers failed: {}",
            errors.join(" | ")
        )))
    }

    async fn synthesize_edge_neural(
        &self,
        text: &str,
        voice: &str,
        rate: &str,
        pitch: &str,
    ) -> Result<Vec<u8>> {
        let conn_id = Uuid::new_v4().simple().to_string();
        let muid = Uuid::new_v4().simple().to_string().to_uppercase();
        let gec = generate_sec_ms_gec(current_unix_secs());
        let gec_version = std::env::var("PEZO_EDGE_SEC_MS_GEC_VERSION")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| EDGE_SEC_MS_GEC_VERSION.to_string());
        let ws_url = format!(
            "{}?TrustedClientToken={}&Sec-MS-GEC={}&Sec-MS-GEC-Version={}&ConnectionId={}",
            self.edge_ws_base, EDGE_TRUSTED_CLIENT_TOKEN, gec, gec_version, conn_id
        );

        let mut request = ws_url
            .into_client_request()
            .map_err(|e| PezoError::Voice(format!("invalid Edge TTS WS URL: {e}")))?;

        let headers = request.headers_mut();
        headers.insert(
            "Origin",
            HeaderValue::from_static("chrome-extension://jdiccldimpdaibmpdkjnbmckianbfold"),
        );
        headers.insert(
            "User-Agent",
            HeaderValue::from_static(
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36 Edg/143.0.0.0",
            ),
        );
        if let Ok(cookie_val) = HeaderValue::from_str(&format!("muid={muid};")) {
            headers.insert("Cookie", cookie_val);
        }
        headers.insert("Pragma", HeaderValue::from_static("no-cache"));
        headers.insert("Cache-Control", HeaderValue::from_static("no-cache"));

        let (mut ws, _) = tokio::time::timeout(self.timeout, tokio_tungstenite::connect_async(request))
            .await
            .map_err(|_| PezoError::Voice("Edge TTS WebSocket connect timed out".into()))?
            .map_err(|e| PezoError::Voice(format!("Edge TTS WebSocket connect failed: {e}")))?;

        let timestamp = Utc::now().format("%a %b %d %Y %H:%M:%S GMT+0000 (Coordinated Universal Time)").to_string();

        let speech_config = format!(
            "X-Timestamp:{timestamp}\r\nContent-Type:application/json; charset=utf-8\r\nPath:speech.config\r\n\r\n{{\"context\":{{\"synthesis\":{{\"audio\":{{\"metadataoptions\":{{\"sentenceBoundaryEnabled\":\"false\",\"wordBoundaryEnabled\":\"false\"}},\"outputFormat\":\"audio-24khz-48kbitrate-mono-mp3\"}}}}}}}}"
        );
        ws.send(Message::Text(speech_config.into()))
            .await
            .map_err(|e| PezoError::Voice(format!("Edge TTS failed sending speech.config: {e}")))?;

        let lang = voice_locale(voice);
        let escaped_text = xml_escape(text);
        let escaped_voice = xml_escape(voice);
        let escaped_rate = xml_escape(rate);
        let escaped_pitch = xml_escape(pitch);
        let ssml_msg = format!(
            "X-RequestId:{conn_id}\r\nContent-Type:application/ssml+xml\r\nX-Timestamp:{timestamp}Z\r\nPath:ssml\r\n\r\n<speak version='1.0' xmlns='http://www.w3.org/2001/10/synthesis' xml:lang='{lang}'><voice name='{escaped_voice}'><prosody pitch='{escaped_pitch}' rate='{escaped_rate}' volume='+0%'>{escaped_text}</prosody></voice></speak>"
        );
        ws.send(Message::Text(ssml_msg.into()))
            .await
            .map_err(|e| PezoError::Voice(format!("Edge TTS failed sending SSML: {e}")))?;

        let mut audio_out: Vec<u8> = Vec::new();
        let deadline = tokio::time::Instant::now() + self.timeout;

        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(PezoError::Voice("Edge TTS timed out waiting for audio stream".into()));
            }
            let next = tokio::time::timeout(remaining, ws.next())
                .await
                .map_err(|_| PezoError::Voice("Edge TTS stream read timed out".into()))?;

            match next {
                Some(Ok(Message::Binary(bin))) => {
                    if bin.len() >= 2 {
                        let header_len = u16::from_be_bytes([bin[0], bin[1]]) as usize;
                        let payload_start = 2 + header_len;
                        if payload_start <= bin.len() {
                            let header_str = String::from_utf8_lossy(&bin[2..payload_start]);
                            if header_str.contains("Path:audio") {
                                audio_out.extend_from_slice(&bin[payload_start..]);
                            }
                        }
                    }
                }
                Some(Ok(Message::Text(txt))) => {
                    if txt.contains("Path:turn.end") {
                        break;
                    }
                }
                Some(Ok(Message::Close(_))) | None => break,
                Some(Err(e)) => {
                    return Err(PezoError::Voice(format!("Edge TTS stream error: {e}")));
                }
                _ => {}
            }
        }

        let _ = ws.close(None).await;

        if audio_out.is_empty() {
            return Err(PezoError::Voice("Edge TTS returned 0 audio bytes".into()));
        }
        Ok(audio_out)
    }

    async fn synthesize_gemini_tts(&self, text: &str) -> Result<(Vec<u8>, String)> {
        let api_key = self
            .resolve_gemini_key()
            .ok_or_else(|| PezoError::Voice("GEMINI_API_KEY not configured for TTS fallback".into()))?;

        let url = format!(
            "{}/models/{}:generateContent",
            self.gemini_native_base_url.trim_end_matches('/'),
            self.gemini_tts_model
        );

        let body = json!({
            "contents": [{ "parts": [{ "text": text }] }],
            "generationConfig": {
                "responseModalities": ["AUDIO"],
                "speechConfig": {
                    "voiceConfig": {
                        "prebuiltVoiceConfig": {
                            "voiceName": self.gemini_tts_voice
                        }
                    }
                }
            }
        });

        let resp = self
            .http
            .post(&url)
            .header("x-goog-api-key", &api_key)
            .json(&body)
            .send()
            .await
            .map_err(|e| PezoError::Voice(format!("Gemini TTS transport error: {e}")))?;

        let status = resp.status();
        if !status.is_success() {
            let preview: String = resp.text().await.unwrap_or_default().chars().take(240).collect();
            return Err(PezoError::Voice(format!(
                "Gemini TTS HTTP {status}: {preview}"
            )));
        }

        let parsed: Value = resp
            .json()
            .await
            .map_err(|e| PezoError::Voice(format!("invalid Gemini TTS JSON: {e}")))?;

        let inline = parsed["candidates"][0]["content"]["parts"]
            .as_array()
            .and_then(|parts| parts.iter().find_map(|p| p.get("inlineData")))
            .ok_or_else(|| PezoError::Voice("Gemini TTS response missing inlineData audio".into()))?;

        let b64 = inline["data"]
            .as_str()
            .ok_or_else(|| PezoError::Voice("Gemini TTS inlineData missing base64 data".into()))?;
        let mime = inline["mimeType"].as_str().unwrap_or("audio/pcm");

        let raw = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .map_err(|e| PezoError::Voice(format!("invalid Gemini TTS base64: {e}")))?;

        if mime.contains("pcm") || mime.contains("L16") {
            let wav = wrap_pcm16_as_wav(&raw, 24_000, 1);
            Ok((wav, "audio/wav".to_string()))
        } else {
            Ok((raw, mime.to_string()))
        }
    }

    async fn transcribe_gemini(&self, req: &SttRequest) -> Result<String> {
        let api_key = self
            .resolve_gemini_key()
            .ok_or_else(|| PezoError::Voice("GEMINI_API_KEY not configured".into()))?;

        let url = format!(
            "{}/models/{}:generateContent",
            self.gemini_native_base_url.trim_end_matches('/'),
            self.gemini_stt_model
        );

        let b64 = base64::engine::general_purpose::STANDARD.encode(&req.audio_bytes);
        let hint = req
            .language_hint
            .as_deref()
            .unwrap_or("Arabic (including Egyptian Arabic) and English");

        let prompt = format!(
            "Transcribe the attached audio accurately in its original spoken language ({hint}). Preserve natural Arabic/English code-switching without translating. Return ONLY the clean transcription text."
        );

        let body = json!({
            "contents": [{
                "parts": [
                    { "text": prompt },
                    { "inlineData": { "mimeType": req.mime_type, "data": b64 } }
                ]
            }],
            "generationConfig": { "temperature": 0.0 }
        });

        let resp = self
            .http
            .post(&url)
            .header("x-goog-api-key", &api_key)
            .json(&body)
            .send()
            .await
            .map_err(|e| PezoError::Voice(format!("Gemini STT transport error: {e}")))?;

        let status = resp.status();
        if !status.is_success() {
            let preview: String = resp.text().await.unwrap_or_default().chars().take(240).collect();
            return Err(PezoError::Voice(format!(
                "Gemini STT HTTP {status}: {preview}"
            )));
        }

        let parsed: Value = resp
            .json()
            .await
            .map_err(|e| PezoError::Voice(format!("invalid Gemini STT JSON: {e}")))?;

        let transcript = parsed["candidates"][0]["content"]["parts"][0]["text"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| PezoError::Voice("Gemini STT returned empty transcript".into()))?;

        Ok(transcript.to_string())
    }

    async fn transcribe_groq_whisper(&self, req: &SttRequest) -> Result<String> {
        let api_key = self
            .resolve_groq_key()
            .ok_or_else(|| PezoError::Voice("GROQ_API_KEY not configured".into()))?;

        let url = format!("{}/audio/transcriptions", self.groq_base_url.trim_end_matches('/'));
        let file_part = reqwest::multipart::Part::bytes(req.audio_bytes.clone())
            .file_name(req.filename.clone())
            .mime_str(&req.mime_type)
            .map_err(|e| PezoError::Voice(format!("invalid audio mime type: {e}")))?;

        let mut form = reqwest::multipart::Form::new()
            .part("file", file_part)
            .text("model", self.groq_whisper_model.clone())
            .text("response_format", "json")
            .text("prompt", "Bilingual Egyptian Arabic and English speech.");

        if let Some(ref lang) = req.language_hint {
            let trimmed = lang.trim();
            if trimmed.len() == 2 {
                form = form.text("language", trimmed.to_lowercase());
            }
        }

        let resp = self
            .http
            .post(&url)
            .bearer_auth(api_key)
            .multipart(form)
            .send()
            .await
            .map_err(|e| PezoError::Voice(format!("Groq Whisper transport error: {e}")))?;

        let status = resp.status();
        if !status.is_success() {
            let preview: String = resp.text().await.unwrap_or_default().chars().take(240).collect();
            return Err(PezoError::Voice(format!(
                "Groq Whisper HTTP {status}: {preview}"
            )));
        }

        let parsed: Value = resp
            .json()
            .await
            .map_err(|e| PezoError::Voice(format!("invalid Groq Whisper JSON: {e}")))?;

        let text = parsed["text"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| PezoError::Voice("Groq Whisper returned empty text".into()))?;

        Ok(text.to_string())
    }
}

fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// Generates Microsoft Edge ReadAloud `Sec-MS-GEC` SHA-256 token (5-minute Windows FILETIME window).
pub fn generate_sec_ms_gec(unix_secs: u64) -> String {
    const WIN_EPOCH_OFFSET: u64 = 11_644_473_600;
    let mut ticks = unix_secs.saturating_add(WIN_EPOCH_OFFSET);
    ticks -= ticks % 300;
    let filetime_100ns = (ticks as u128) * 10_000_000u128;
    let input = format!("{filetime_100ns}{EDGE_TRUSTED_CLIENT_TOKEN}");
    let digest = Sha256::digest(input.as_bytes());
    let mut hex = String::with_capacity(64);
    for b in digest {
        hex.push_str(&format!("{b:02X}"));
    }
    hex
}

fn voice_locale(voice: &str) -> &str {
    let parts: Vec<&str> = voice.split('-').collect();
    if parts.len() >= 2 {
        let len = parts[0].len() + 1 + parts[1].len();
        &voice[..len]
    } else {
        "ar-EG"
    }
}

fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for c in input.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

/// Wraps signed 16-bit little-endian PCM bytes in a standard RIFF/WAV container.
pub fn wrap_pcm16_as_wav(pcm: &[u8], sample_rate: u32, channels: u16) -> Vec<u8> {
    let bits_per_sample: u16 = 16;
    let byte_rate = sample_rate * (channels as u32) * (bits_per_sample as u32 / 8);
    let block_align = channels * (bits_per_sample / 8);
    let data_len = pcm.len() as u32;
    let riff_len = 36u32.saturating_add(data_len);

    let mut out = Vec::with_capacity(44 + pcm.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_len.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM format
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&bits_per_sample.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.extend_from_slice(pcm);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{http::StatusCode, routing::post, Json, Router};

    #[test]
    fn sec_ms_gec_is_64_char_uppercase_hex_and_wav_header_is_valid() {
        let token = generate_sec_ms_gec(1_735_560_000);
        assert_eq!(token.len(), 64);
        assert!(token.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_lowercase()));

        let wav = wrap_pcm16_as_wav(&[0u8; 32], 24_000, 1);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(wav.len(), 44 + 32);

        assert_eq!(voice_locale("ar-EG-SalmaNeural"), "ar-EG");
        assert_eq!(xml_escape("أهلاً & <Pezo>"), "أهلاً &amp; &lt;Pezo&gt;");
    }

    #[tokio::test]
    async fn tts_falls_back_to_gemini_and_stt_falls_back_to_groq_whisper() {
        // Mock Gemini TTS + failing Gemini STT + succeeding Groq Whisper
        let pcm_b64 = base64::engine::general_purpose::STANDARD.encode([1u8, 2, 3, 4]);
        let mock_app = Router::new()
            .route(
                "/v1beta/models/gemini-2.5-flash-preview-tts:generateContent",
                post(move || {
                    let data = pcm_b64.clone();
                    async move {
                        Json(json!({
                            "candidates": [{
                                "content": {
                                    "parts": [{
                                        "inlineData": {
                                            "mimeType": "audio/pcm",
                                            "data": data
                                        }
                                    }]
                                }
                            }]
                        }))
                    }
                }),
            )
            .route(
                "/v1beta/models/gemini-2.5-flash:generateContent",
                post(|| async { (StatusCode::TOO_MANY_REQUESTS, "quota") }),
            )
            .route(
                "/openai/v1/audio/transcriptions",
                post(|| async { Json(json!({ "text": "شغّل Pezo على اللابتوب" })) }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, mock_app).await.unwrap();
        });

        let mut cfg = PezoConfig::for_paths("t.db".into(), "s.json".into(), ".".into());
        cfg.gemini.api_key = Some("test-gemini".into());
        cfg.voice.gemini_native_base_url = format!("http://{addr}/v1beta");
        cfg.voice.groq_api_key = Some("test-groq".into());
        cfg.voice.groq_base_url = format!("http://{addr}/openai/v1");

        let mut engine = VoiceEngine::from_config(&cfg).unwrap();
        // Point Edge WS to an unreachable local port so TTS exercises automatic Gemini fallback.
        engine.edge_ws_base = "ws://127.0.0.1:1/edge".into();

        let tts = engine
            .synthesize(&TtsRequest {
                text: "أهلاً يا Pezo".into(),
                voice: Some("ar-EG-SalmaNeural".into()),
                rate: "+0%".into(),
                pitch: "+0Hz".into(),
            })
            .await
            .unwrap();
        assert_eq!(tts.provider, VoiceProvider::GeminiTts);
        assert!(tts.fallback_used);
        assert_eq!(tts.content_type, "audio/wav");
        assert_eq!(&tts.audio_bytes[0..4], b"RIFF");

        let stt = engine
            .transcribe(&SttRequest {
                audio_bytes: vec![0u8; 64],
                mime_type: "audio/wav".into(),
                filename: "clip.wav".into(),
                language_hint: Some("ar-EG,en".into()),
            })
            .await
            .unwrap();
        assert_eq!(stt.provider, VoiceProvider::GroqWhisper);
        assert!(stt.fallback_used);
        assert_eq!(stt.text, "شغّل Pezo على اللابتوب");
    }
}
