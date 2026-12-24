use std::collections::HashSet;

use crate::index::db::ProjectIndex;
use crate::ingest::chunk::Chunk;
use crate::retrieval::citations::Citation;

#[derive(Debug, Clone)]
pub struct ScoredChunk {
    pub chunk: Chunk,
    pub score: f32,
}

/// Common English words that carry no retrieval signal. Treating them as
/// keywords made almost every chunk match almost every conversational prompt
/// ("can you help me with office work?"), so irrelevant sources were injected
/// into general chat. See docs/unsolicited-pdf-reading.md.
const STOPWORDS: &[&str] = &[
    "a", "about", "an", "and", "are", "as", "at", "be", "by", "can", "do", "does", "for",
    "from", "have", "help", "how", "i", "in", "is", "it", "me", "my", "of", "on", "or",
    "that", "the", "this", "to", "was", "what", "when", "where", "which", "who", "will",
    "with", "work", "you", "your",
];

/// A chunk must cover at least this share of the query's distinct substantive
/// tokens (and reach `MIN_RELEVANCE_SCORE`) before it is injected as context.
const MIN_COVERAGE: f32 = 0.4;
const MIN_RELEVANCE_SCORE: f32 = 0.85;

/// Tokenizes text into lowercase normalized alphanumeric keywords.
pub fn tokenize(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| t.len() > 1)
        .map(|s| s.to_string())
        .collect()
}

/// The tokens that actually mean something for retrieval: tokenized, with
/// stopwords removed. A greeting or small-talk prompt can end up empty here,
/// in which case retrieval correctly returns nothing.
pub fn substantive_tokens(text: &str) -> Vec<String> {
    tokenize(text)
        .into_iter()
        .filter(|token| !STOPWORDS.contains(&token.as_str()))
        .collect()
}

/// Top-k BM25 / keyword relevance search across indexed chunks.
///
/// Only chunks covering at least `MIN_COVERAGE` of the query's distinct
/// substantive tokens (and scoring at least `MIN_RELEVANCE_SCORE`) qualify, so
/// a passing mention of one common word no longer drags arbitrary sources
/// into unrelated conversations.
pub fn search_chunks(index: &ProjectIndex, query: &str, limit: usize) -> Vec<ScoredChunk> {
    let query_tokens = substantive_tokens(query);
    if query_tokens.is_empty() {
        return Vec::new();
    }
    let query_set: HashSet<&String> = query_tokens.iter().collect();
    let mut scored: Vec<ScoredChunk> = Vec::new();

    for chunk in &index.chunks {
        let chunk_tokens = tokenize(&chunk.content);
        if chunk_tokens.is_empty() {
            continue;
        }
        let chunk_substantive: HashSet<String> = substantive_tokens(&chunk.content).into_iter().collect();

        let distinct_matches = query_set
            .iter()
            .filter(|token| chunk_substantive.contains(token.as_str()))
            .count();
        if distinct_matches == 0 {
            continue;
        }

        let term_freq = chunk_tokens
            .iter()
            .filter(|token| query_set.contains(token) && !STOPWORDS.contains(&token.as_str()))
            .count();
        let tf = term_freq as f32 / chunk_tokens.len() as f32;
        let coverage = distinct_matches as f32 / query_set.len() as f32;
        let score = coverage * 2.0 + tf * 10.0;

        if coverage >= MIN_COVERAGE && score >= MIN_RELEVANCE_SCORE {
            scored.push(ScoredChunk {
                chunk: chunk.clone(),
                score,
            });
        }
    }

    scored.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
    scored.truncate(limit);
    scored
}

/// Converts scored chunks into structured citations for the UI.
pub fn format_citations(chunks: &[ScoredChunk]) -> Vec<Citation> {
    chunks
        .iter()
        .enumerate()
        .map(|(i, sc)| {
            let passage = if sc.chunk.content.len() > 200 {
                format!("{}…", &sc.chunk.content[..200])
            } else {
                sc.chunk.content.clone()
            };
            Citation {
                index: i + 1,
                file_name: sc.chunk.file_name.clone(),
                page: sc.chunk.page,
                passage: Some(passage),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ingest::chunk::Chunk;

    fn index_with(files: &[(&str, &str)]) -> ProjectIndex {
        ProjectIndex {
            chunks: files
                .iter()
                .map(|(file_name, content)| Chunk {
                    file_name: (*file_name).to_string(),
                    content: (*content).to_string(),
                    page: None,
                    chunk_index: 0,
                })
                .collect(),
            indexed_files: Default::default(),
        }
    }

    #[test]
    fn stopword_only_questions_retrieve_nothing() {
        let index = index_with(&[("paper.pdf", "In this work we can show how our approach can help you")]);
        assert!(search_chunks(&index, "can you help me with office work?", 4).is_empty());
    }

    #[test]
    fn a_single_passing_match_does_not_qualify() {
        // Only 1 of 4 substantive tokens present: below the coverage bar.
        let index = index_with(&[("paper.pdf", "transformers are compared with standard models can achieve")]);
        assert!(search_chunks(&index, "transformers budget quarterly zebra", 4).is_empty());
    }

    #[test]
    fn a_real_match_still_retrieves() {
        let index = index_with(&[
            ("budget.md", "The zebra budget reconciles quarterly with strong reserves"),
            ("notes.md", "Cooking recipes for dinner tonight"),
        ]);
        let hits = search_chunks(&index, "zebra budget", 4);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].chunk.file_name, "budget.md");
    }

    #[test]
    fn stopwords_are_filtered_from_the_query() {
        assert_eq!(
            substantive_tokens("what does the zebra budget do?"),
            vec!["zebra".to_string(), "budget".to_string()]
        );
    }
}
