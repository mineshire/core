use serde::Serialize;

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Remote {
    pub id: String,
    pub server_id: String,
    pub file: String,
    pub size: u64,
    pub created: u64,
}

pub fn beyond<'a>(all: &'a [Remote], server_id: &'a str, keep: u32, protect: Option<&'a str>) -> impl Iterator<Item = &'a Remote> {
    all.iter()
        .filter(move |b| b.server_id == server_id)
        .skip(keep as usize)
        .filter(move |b| keep > 0 && Some(b.id.as_str()) != protect)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_oldest_beyond_the_limit_are_dropped_and_never_the_new_one() {
        let made = |id: &str| Remote { id: id.into(), server_id: "a".into(), file: id.into(), size: 1, created: 0 };
        let all = [made("3"), made("2"), made("1")];
        let ids = |keep, protect| beyond(&all, "a", keep, protect).map(|b| b.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(1, None), ["2", "1"]);
        assert_eq!(ids(1, Some("1")), ["2"]);
        assert!(ids(0, None).is_empty());
    }
}
