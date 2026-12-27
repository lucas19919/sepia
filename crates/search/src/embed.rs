//! Turns text into vectors, with a model on this machine by default (`local`), or whichever endpoint AI Studio gives this
//! job.

use crate::local::{self, Does, Local, chosen};
use fastembed::{InitOptionsUserDefined, Pooling, QuantizationMode, TextEmbedding, UserDefinedEmbeddingModel};
use postgres::GenericClient;
use sepia_gateway::{Endpoint, Exchange, Purpose};
use std::collections::HashMap;
use std::sync::Mutex;

/// How many texts go to the model at once.
pub const BATCH: usize = 64;

/// How close a match by meaning has to be with a model nobody could measure.
pub const CLOSEST: f64 = 0.65;

/// How much further a passage may be than a title, as a share. A passage says more than the question does, so it's
/// further from it: on 42 questions about 41 documents, this lost none of the right passages, and most nonsense found
/// nothing.
pub const FURTHER: f64 = 1.23;

/// Whatever is set to make this store's vectors.
pub enum Embedder {
    Local(Local),
    Hosted(Endpoint),
}

impl Embedder {
    /// What the store is set to use, or an error if that can't be worked out, so nothing goes anywhere it shouldn't.
    pub fn for_store<C: GenericClient>(client: &mut C, levels: &[String]) -> Result<Self, String> {
        Ok(match sepia_gateway::for_job(client, levels, "embeddings")? {
            Some(endpoint) => Embedder::Hosted(endpoint),
            None => Embedder::Local(chosen(client)?.local(Does::Search).ok_or("No model is chosen for search.")?),
        })
    }

    /// What vectors are marked as made with. Vectors can only be compared within one model.
    pub fn name(&self) -> String {
        match self {
            Embedder::Local(model) => model.name.clone(),
            Embedder::Hosted(endpoint) => match endpoint.dimensions {
                Some(dimensions) => format!("{}/{}/{dimensions}", endpoint.name, endpoint.model),
                None => format!("{}/{}", endpoint.name, endpoint.model),
            },
        }
    }

    /// The highest level of text it may receive, if there's a limit. The local model stays on this machine.
    pub fn highest_level(&self) -> Option<usize> {
        match self {
            Embedder::Local(_) => None,
            Embedder::Hosted(endpoint) => Some(endpoint.highest_level),
        }
    }

    /// The compartments of text it may receive, if there's a limit. A hosted endpoint has none unless a manager named
    /// them, so text in a compartment stays on this machine.
    pub fn compartments(&self) -> Option<&[String]> {
        match self {
            Embedder::Local(_) => None,
            Embedder::Hosted(endpoint) => Some(&endpoint.compartments),
        }
    }

    /// How close a title has to be to a question to match it by meaning.
    pub fn closest(&self) -> f64 {
        match self {
            Embedder::Local(model) => model.closest.unwrap_or_else(|| self.measured(&model.name)),
            Embedder::Hosted(endpoint) => endpoint.closest_distance.unwrap_or(CLOSEST),
        }
    }

    /// The same for a passage.
    pub fn closest_passage(&self) -> f64 {
        self.closest() * FURTHER
    }

    /// How close a match has to be with a firm's own model on this machine that doesn't say, measured the first time.
    fn measured(&self, name: &str) -> f64 {
        static MEASURED: Mutex<Option<HashMap<String, f64>>> = Mutex::new(None);
        let mut measured = MEASURED.lock().unwrap_or_else(|broken| broken.into_inner());
        let known = measured.get_or_insert_default();
        if let Some(closest) = known.get(name) {
            return *closest;
        }
        let Ok(scale) = crate::scale::measure(self).0 else { return CLOSEST };
        known.insert(name.to_string(), scale.closest);
        scale.closest
    }

    /// Embeds what's kept, to be found later, and hands back what to put on the record if it left this machine.
    pub fn embed(&self, texts: &[String]) -> (Result<Vec<Vec<f32>>, String>, Option<Exchange>) {
        self.embed_as(texts, |model| &model.passage)
    }

    /// Embeds a question, to find what's kept with.
    pub fn ask(&self, question: &str) -> (Result<Vec<Vec<f32>>, String>, Option<Exchange>) {
        self.ask_all(&[question.to_string()])
    }

    pub(crate) fn ask_all(&self, questions: &[String]) -> (Result<Vec<Vec<f32>>, String>, Option<Exchange>) {
        self.embed_as(questions, |model| &model.question)
    }

    fn embed_as(&self, texts: &[String], before: impl Fn(&Local) -> &String) -> (Result<Vec<Vec<f32>>, String>, Option<Exchange>) {
        match self {
            Embedder::Local(model) => match before(model).as_str() {
                "" => (embed(&model.name, texts), None),
                before => (embed(&model.name, &texts.iter().map(|text| format!("{before}{text}")).collect::<Vec<_>>()), None),
            },
            Embedder::Hosted(endpoint) => {
                let (vectors, exchange) = sepia_gateway::embed(endpoint, texts);
                (vectors, Some(exchange))
            }
        }
    }
}

/// What every embedding call goes on the record as, apart from who asked.
pub fn purpose() -> Purpose {
    Purpose { job: "embeddings".to_string(), ..Purpose::default() }
}

/// The model that's loaded, by name. Only one is kept, so choosing another gives back the first one's memory. One that
/// didn't load isn't kept, so it works as soon as its files are there.
static LOADED: Mutex<Option<(String, TextEmbedding)>> = Mutex::new(None);

fn load(name: &str) -> Result<TextEmbedding, String> {
    let (model, tokens) = local::files(name)?;
    let model = std::fs::read(&model).map_err(|e| format!("The model `{name}` couldn't be read: {e}"))?;
    let model = UserDefinedEmbeddingModel::new(model, tokens).with_pooling(Pooling::Mean).with_quantization(QuantizationMode::Dynamic);
    TextEmbedding::try_new_from_user_defined(model, InitOptionsUserDefined::new().with_environment(crate::scan::runtime()?)).map_err(|e| format!("The model `{name}` didn't load: {e}"))
}

/// Embeds texts with a model on this machine, loading it the first time. It takes a moment, so only what needs it asks.
fn embed(name: &str, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
    let mut loaded = LOADED.lock().unwrap_or_else(|broken| {
        let mut held = broken.into_inner();
        *held = None;
        held
    });
    if loaded.as_ref().is_none_or(|(held, _)| held != name) {
        *loaded = None;
        *loaded = Some((name.to_string(), load(name)?));
    }
    let (_, model) = loaded.as_mut().expect("it was just loaded");
    model.embed(texts, Some(BATCH)).map_err(|e| format!("Embedding failed: {e}"))
}

/// A vector as pgvector reads it from text.
pub fn as_sql(vector: &[f32]) -> String {
    let parts: Vec<String> = vector.iter().map(f32::to_string).collect();
    format!("[{}]", parts.join(","))
}
