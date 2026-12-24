use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Overworld,
    Nether,
    End,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Overworld => "overworld",
            Kind::Nether => "nether",
            Kind::End => "end",
        }
    }
}

const LINKS: [(&str, Kind); 2] = [("_nether", Kind::Nether), ("_the_end", Kind::End)];

pub fn kind_of(folder: &Path) -> Option<Kind> {
    let has = |name: &str| folder.join(name).is_dir();
    if has("region") {
        Some(Kind::Overworld)
    } else if has("DIM-1") {
        Some(Kind::Nether)
    } else if has("DIM1") {
        Some(Kind::End)
    } else {
        None
    }
}

fn fits(folder: &Path, expected: Kind) -> bool {
    kind_of(folder).is_none_or(|kind| kind == expected)
}

pub(crate) fn linked(base: &Path, name: &str) -> Vec<(Kind, PathBuf)> {
    LINKS
        .iter()
        .map(|(suffix, kind)| (*kind, base.join(format!("{name}{suffix}"))))
        .filter(|(kind, path)| path.is_dir() && fits(path, *kind))
        .collect()
}

pub(crate) fn dimensions_of(base: &Path, name: &str) -> Vec<PathBuf> {
    linked(base, name).into_iter().map(|(_, path)| path).collect()
}

pub(crate) fn link_of(base: &Path, name: &str) -> Option<(String, Kind)> {
    LINKS.iter().find_map(|(suffix, kind)| {
        let parent = name.strip_suffix(suffix).filter(|p| !p.is_empty())?;
        (base.join(parent).join("level.dat").is_file() && fits(&base.join(name), *kind)).then(|| (parent.to_string(), *kind))
    })
}

pub(crate) fn is_dimension(base: &Path, name: &str) -> bool {
    link_of(base, name).is_some()
}

pub(crate) fn require_standalone(base: &Path, name: &str) -> Result<(), String> {
    match link_of(base, name) {
        Some((parent, _)) => Err(format!("That belongs to “{parent}”. Change it from there.")),
        None => Ok(()),
    }
}
