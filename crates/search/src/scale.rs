//! How close is close enough? Each model for search has its own scale: one puts a match at 0.6 and the next at 0.17. So
//! a model Sepia doesn't know is asked about a few titles and questions of Sepia's own, which hold nothing of a firm's,
//! and the limit goes where it best tells the right title from the others.

use crate::embed::Embedder;
use sepia_gateway::Exchange;

/// Questions, and the title each should find, in a shape like the index's own.
const PAIRS: [(&str, &str); 24] = [
    ("something to sit on at a desk", "Office chair | Something we buy or make."),
    ("cycling parts", "Bicycle chain | Something we buy or make."),
    ("Fahrradkette", "Bicycle chain | Something we buy or make."),
    ("Mehl zum Backen", "Wheat flour | Something we buy or make."),
    ("bakery", "Sunrise Bakery Supplies | A firm we buy from."),
    ("timber merchant", "Riverside Timber Merchants | A firm we buy from."),
    ("a firm that can't repay its debts", "They have missed three loan repayments this year | A firm we buy from."),
    ("cleaning company", "Glanz & Sauber Gebäudereinigung | Eine Firma, von der wir kaufen."),
    ("lawyer", "Kanzlei Brandt Rechtsanwälte | Eine Firma, von der wir kaufen."),
    ("Stromanbieter", "Tannbrück municipal power and gas | A firm we buy from."),
    ("Schrauben und Muttern", "Hex bolt M8 galvanised | An article in our catalogue."),
    ("something to put out a fire", "Feuerlöscher 6 kg | Ein Artikel."),
    ("Schmiermittel", "Hydraulic oil | A material."),
    ("Sicherheitsschuhe", "Safety boots size 43 | Protective equipment."),
    ("late delivery", "Lieferverzug Bestellung 4711 | Eine Reklamation."),
    ("customer wants money back", "Refund request for order 1182 | A support case."),
    ("Rechnung nicht bezahlt", "Overdue invoice | An invoice to a customer."),
    ("broken pump", "Pump failure on line 2 | A fault someone reported."),
    ("roof repair", "Dachsanierung Halle 3 | Ein Projekt."),
    ("laptop for the new colleague", "Notebook 14 inch | A device we lend out."),
    ("winter tyres", "Winterreifen 205/55 R16 | A product we sell."),
    ("Hochzeitstorte", "Three-tier wedding cake | A product we sell."),
    ("time off in summer", "Urlaubsantrag Juli | Ein Antrag."),
    ("how much heating costs us", "Gasrechnung Januar | Eine Rechnung."),
];

/// What a model for search was found to be.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scale {
    /// How long its vectors are.
    pub length: usize,
    /// How close a match has to be.
    pub closest: f64,
}

/// How far apart two vectors are, as the store says it: 0 for the same direction, 1 for nothing in common.
fn apart(a: &[f32], b: &[f32]) -> f64 {
    let dot = |x: &[f32], y: &[f32]| x.iter().zip(y).map(|(p, q)| f64::from(*p) * f64::from(*q)).sum::<f64>();
    let size = (dot(a, a) * dot(b, b)).sqrt();
    if size > 0.0 { 1.0 - dot(a, b) / size } else { 1.0 }
}

/// The limit that lets in the most right ones for the fewest wrong ones, halfway to the next one it leaves out.
fn best_split(right: &[f64], wrong: &[f64]) -> f64 {
    let within = |of: &[f64], limit: f64| of.iter().filter(|d| **d <= limit).count() as f64 / of.len().max(1) as f64;
    let worth = |limit: f64| within(right, limit) - within(wrong, limit);
    let mut limits = right.to_vec();
    limits.sort_by(f64::total_cmp);
    let best = limits.iter().copied().max_by(|a, b| worth(*a).total_cmp(&worth(*b))).unwrap_or(crate::embed::CLOSEST);
    let next = right.iter().chain(wrong).copied().filter(|d| *d > best).min_by(f64::total_cmp).unwrap_or(best);
    (best + next) / 2.0
}

/// Measures a model for search, and gives what to put on the record if the pairs left this machine.
pub fn measure(embedder: &Embedder) -> (Result<Scale, String>, Vec<Exchange>) {
    let mut record = Vec::new();
    let titles: Vec<String> = PAIRS.iter().map(|(_, title)| title.to_string()).collect();
    let questions: Vec<String> = PAIRS.iter().map(|(question, _)| question.to_string()).collect();
    let mut vectors = Vec::new();
    for (vectors_of, exchange) in [embedder.embed(&titles), embedder.ask_all(&questions)] {
        record.extend(exchange);
        match vectors_of {
            Ok(found) => vectors.push(found),
            Err(why) => return (Err(why), record),
        }
    }
    let (titles, questions) = (&vectors[0], &vectors[1]);
    let (mut right, mut wrong) = (Vec::new(), Vec::new());
    for (i, question) in questions.iter().enumerate() {
        for (j, title) in titles.iter().enumerate() {
            // The two that ask for a bicycle chain are both right about either.
            if i == j {
                right.push(apart(question, title));
            } else if PAIRS[i].1 != PAIRS[j].1 {
                wrong.push(apart(question, title));
            }
        }
    }
    let length = titles.first().map(Vec::len).unwrap_or(0);
    (Ok(Scale { length, closest: (best_split(&right, &wrong) * 1000.0).round() / 1000.0 }), record)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_limit_goes_between_the_right_ones_and_the_wrong_ones() {
        assert_eq!(best_split(&[0.1, 0.2, 0.3], &[0.5, 0.6]), 0.4);
        // One right answer far out isn't worth letting most of the wrong ones in.
        assert!(best_split(&[0.1, 0.2, 0.3, 0.9], &[0.5, 0.6, 0.7, 0.8]) < 0.5);
        assert!((apart(&[1.0, 0.0], &[2.0, 0.0])).abs() < 1e-9 && (apart(&[1.0, 0.0], &[0.0, 1.0]) - 1.0).abs() < 1e-9);
    }
}
