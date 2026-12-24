use super::loaders::minecraft_of;
use super::plans;
use super::version::{compare, newest};

#[test]
fn neoforge_builds_map_to_their_minecraft_version() {
    assert_eq!(minecraft_of("21.1.172").as_deref(), Some("1.21.1"));
    assert_eq!(minecraft_of("21.0.5-beta").as_deref(), Some("1.21"));
    assert_eq!(minecraft_of("26.3.0.36").as_deref(), Some("26.3"));
    assert_eq!(minecraft_of("26.3.1.4").as_deref(), Some("26.3.1"));
    assert_eq!(minecraft_of("nonsense"), None);
    assert_eq!(minecraft_of("0.1.2"), None);
}

#[test]
fn the_newest_version_compares_numbers_not_text() {
    assert_eq!(newest(["1.9".to_string(), "1.21.4".to_string(), "1.21".to_string()]).as_deref(), Some("1.21.4"));
    assert_eq!(newest(["26.3".to_string(), "1.21.11".to_string()]).as_deref(), Some("26.3"));
    assert_eq!(newest(["24w14a".to_string()]), None);
    assert_eq!(compare("1.12", "1.9"), std::cmp::Ordering::Greater);
}

#[test]
fn every_offered_software_has_a_name() {
    let ids: Vec<_> = plans::SOFTWARE.iter().map(|s| s.0).collect();
    for expected in ["vanilla", "paper", "folia", "purpur", "spigot", "fabric", "quilt", "forge", "neoforge"] {
        assert!(ids.contains(&expected), "{expected} is missing");
    }
}

#[tokio::test]
#[ignore = "asks the real download sites"]
async fn every_offered_software_makes_a_plan_from_its_own_api() {
    for (id, _) in plans::SOFTWARE {
        let plan = plans::plan(id, None).await.unwrap_or_else(|e| panic!("{id}: {e}"));
        assert!(!plan.steps.is_empty() && !plan.launch.is_empty() && plan.java >= 8, "{id}");
        println!("{id} {} java {}", plan.version, plan.java);
    }
}
