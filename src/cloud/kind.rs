use serde::Serialize;

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Cloud {
    Drive,
    Dropbox,
    OneDrive,
}

impl Cloud {
    pub fn parse(text: &str) -> Result<Self, String> {
        match text {
            "" | "drive" => Ok(Self::Drive),
            "dropbox" => Ok(Self::Dropbox),
            "onedrive" => Ok(Self::OneDrive),
            _ => Err("Mineshire doesn’t know that cloud.".into()),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Drive => "Google Drive",
            Self::Dropbox => "Dropbox",
            Self::OneDrive => "OneDrive",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Drive => "drive",
            Self::Dropbox => "dropbox",
            Self::OneDrive => "onedrive",
        }
    }

    pub fn streams(self) -> bool {
        self != Self::OneDrive
    }
}
