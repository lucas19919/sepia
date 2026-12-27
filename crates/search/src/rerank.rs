//! Sorts what a search found, best first: a model reads the question together with each passage, and says how well the
//! passage answers it. Searching compares two texts read apart, which is quick over everything there is, and this is
//! slower and much more exact, so it reads only the first few. The model is one on this machine by default, or whichever
//! endpoint AI Studio gives the job.

use crate::local::{self, Does, Local, chosen};
use fastembed::{OnnxSource, RerankInitOptionsUserDefined, TextRerank, UserDefinedRerankingModel};
use postgres::GenericClient;
use sepia_gateway::{Endpoint, Exchange};
use std::collections::BTreeSet;
use std::sync::Mutex;

/// The most of a question and a passage a model here reads, in tokens. It's enough for a passage's name and most of what it
/// says, and reading on found nothing more on the test questions.
const LONGEST: usize = 256;

/// How many passages go to the model at once. A few of about one length are read quicker than many padded to the longest.
const AT_ONCE: usize = 4;

/// How much the model's order counts against search's own. Search is still better at a number or a name as it stands, so
/// both say where a passage goes.
const COUNTS: f64 = 2.0;
const SMOOTH: f64 = 10.0;

pub enum Reranker {
    Local(Local),
    Hosted(Endpoint),
}

impl Reranker {
    /// What the store is set to sort with and how many passages it reads for a search, none if it's off, or an error if
    /// that can't be worked out, so nothing goes anywhere it shouldn't.
    pub fn for_store<C: GenericClient>(client: &mut C, levels: &[String]) -> Result<Option<(Self, usize)>, String> {
        let chosen = chosen(client)?;
        let model = match sepia_gateway::for_job(client, levels, Does::Rerank.job())? {
            Some(endpoint) => Some(Reranker::Hosted(endpoint)),
            None => chosen.local(Does::Rerank).map(Reranker::Local),
        };
        Ok(model.map(|m| (m, chosen.reads())))
    }

    /// Whether it may be sent what someone with this clearance may read, and may answer them: a model trained on a firm's
    /// data answers only who may read that data. One on this machine may always.
    pub fn may_read(&self, level: usize, compartments: &BTreeSet<String>) -> bool {
        match self {
            Reranker::Local(_) => true,
            Reranker::Hosted(endpoint) => {
                level <= endpoint.highest_level
                    && compartments.iter().all(|c| endpoint.compartments.contains(c))
                    && endpoint.trained_level.is_none_or(|l| l <= level)
                    && endpoint.trained_compartments.iter().all(|c| compartments.contains(c))
            }
        }
    }

    /// How well each passage answers the question, in the order they were given, more for better, and what to put on the
    /// record if they left this machine.
    pub fn score(&self, question: &str, passages: &[String]) -> (Result<Vec<f64>, String>, Option<Exchange>) {
        match self {
            Reranker::Local(model) => (score(&model.name, question, passages), None),
            Reranker::Hosted(endpoint) => {
                let (scores, exchange) = sepia_gateway::rerank(endpoint, question, passages);
                (scores, Some(exchange))
            }
        }
    }
}

/// The order passages go in, as their places before, from how the model scored them. Those past the scores stay behind.
pub fn order(scores: &[f64]) -> Vec<usize> {
    let mut by_score: Vec<usize> = (0..scores.len()).collect();
    by_score.sort_by(|a, b| scores[*b].total_cmp(&scores[*a]));
    let mut worth: Vec<(f64, usize)> = by_score.iter().enumerate().map(|(place, before)| (COUNTS / (SMOOTH + place as f64) + 1.0 / (SMOOTH + *before as f64), *before)).collect();
    worth.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    worth.into_iter().map(|(_, before)| before).collect()
}

/// The model that's loaded, by name. Only one is kept, so choosing another gives back the first one's memory. One that
/// didn't load isn't kept, so it works as soon as its files are there.
static LOADED: Mutex<Option<(String, TextRerank)>> = Mutex::new(None);

fn load(name: &str) -> Result<TextRerank, String> {
    let (model, tokens) = local::files(name)?;
    TextRerank::try_new_from_user_defined(UserDefinedRerankingModel::new(OnnxSource::File(model), tokens), RerankInitOptionsUserDefined::new().with_max_length(LONGEST).with_environment(crate::scan::runtime()?))
        .map_err(|e| format!("The model `{name}` didn't load: {e}"))
}

fn score(name: &str, question: &str, passages: &[String]) -> Result<Vec<f64>, String> {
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
    // Read shortest first, so a short passage isn't padded to the length of a long one.
    let mut by_length: Vec<usize> = (0..passages.len()).collect();
    by_length.sort_by_key(|i| passages[*i].len());
    let texts: Vec<&str> = by_length.iter().map(|i| passages[*i].as_str()).collect();
    let mut scores = vec![0.0; passages.len()];
    for found in model.rerank(question, &texts, false, Some(AT_ONCE)).map_err(|e| format!("The model `{name}` couldn't sort what was found: {e}"))? {
        scores[by_length[found.index]] = f64::from(found.score);
    }
    Ok(scores)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_models_order_counts_twice_and_searchs_once() {
        // The best for both stays first, and one the model likes best climbs from the end.
        assert_eq!(order(&[9.0, 1.0, 2.0]), [0, 2, 1]);
        assert_eq!(order(&[0.1, 0.2, 0.3, 0.4, 9.0])[0], 4);
        // Scored alike, they stay as they were.
        assert_eq!(order(&[1.0, 1.0, 1.0]), [0, 1, 2]);
        assert!(order(&[]).is_empty());
    }
}
