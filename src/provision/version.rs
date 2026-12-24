use std::cmp::Ordering;

fn parts(id: &str) -> Option<Vec<u64>> {
    id.split('.').map(|p| p.parse().ok()).collect()
}

pub fn compare(a: &str, b: &str) -> Ordering {
    match (parts(a), parts(b)) {
        (Some(x), Some(y)) => x.cmp(&y),
        (Some(_), None) => Ordering::Greater,
        (None, Some(_)) => Ordering::Less,
        (None, None) => a.cmp(b),
    }
}

pub fn newest(ids: impl IntoIterator<Item = String>) -> Option<String> {
    ids.into_iter().filter(|id| parts(id).is_some()).max_by(|a, b| compare(a, b))
}
