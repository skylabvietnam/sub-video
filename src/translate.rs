//! Translates sentence by sentence with NLLB-200 (CTranslate2, int8, locally on the CPU).

use std::sync::{Mutex, OnceLock};

use anyhow::{Context, Result};
use ct2rs::tokenizers::hf;
use ct2rs::{Config, Tokenizer, TranslationOptions, Translator};

use crate::config::CONFIG;

/// NLLB tokenizer; a source sentence looks like `<language code> ... </s>`. Both tokens are added here because
/// `tokenizer.json` always adds the English code.
struct Nllb(hf::Tokenizer);

impl Tokenizer for Nllb {
    fn encode(&self, input: &str) -> Result<Vec<String>> {
        let mut tokens = vec![CONFIG.translate_src.clone()];
        tokens.extend(self.0.encode(input)?);
        tokens.push("</s>".into());
        Ok(tokens)
    }

    fn decode(&self, tokens: Vec<String>) -> Result<String> {
        self.0.decode(tokens)
    }
}

/// The first call downloads and loads the model.
fn translator() -> Result<&'static Translator<Nllb>> {
    static TRANSLATOR: OnceLock<Translator<Nllb>> = OnceLock::new();
    static LOADING: Mutex<()> = Mutex::new(());
    let _guard = LOADING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(t) = TRANSLATOR.get() {
        return Ok(t);
    }
    let dir = crate::models::translator_dir()?;
    let mut tokenizer = hf::Tokenizer::new(&dir)?;
    tokenizer.disable_spacial_token();
    let config = Config { num_threads_per_replica: CONFIG.threads, ..Config::default() };
    let t = Translator::with_tokenizer(&dir, Nllb(tokenizer), &config).context("Cannot load the translation model")?;
    Ok(TRANSLATOR.get_or_init(|| t))
}

pub fn translate(text: &str) -> Result<String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(String::new());
    }
    let options = TranslationOptions::<String, String> {
        beam_size: 2,
        max_decoding_length: 100,
        no_repeat_ngram_size: 3,
        repetition_penalty: 1.3,
        ..Default::default()
    };
    let target = vec![vec![CONFIG.translate_tgt.as_str()]];
    let out = translator()?.translate_batch_with_target_prefix(&[text], &target, &options, None)?;
    Ok(out.into_iter().next().map(|(t, _)| t.trim().to_string()).unwrap_or_default())
}
