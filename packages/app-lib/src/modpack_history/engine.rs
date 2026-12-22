use super::model::{
    ContentId, ContentItem, FileItem, FileOrigin, Mine, Snapshot,
};
use super::workspace::{FileRead, FileScope, FileStat, Workspace};
use super::{
    MAX_BINARY_HASH_BYTES, MAX_READ_BYTES_PER_RECONCILE, MAX_TEXT_BYTES,
    MAX_TRACKED_FILES, MAX_WALK_DEPTH,
};
use crate::invite::config_bundle::hash_bytes;
use crate::ssh::content::model::{ContentKind, Side};
use futures::stream::{self, StreamExt};
use std::collections::BTreeSet;

const ALWAYS_TRACKED_ROOTS: [&str; 3] = ["config", "defaultconfigs", "kubejs"];
const DATAPACKS_FOLDER: &str = "datapacks";
const READ_CONCURRENCY: usize = 8;

fn is_content_folder(segment: &str) -> bool {
    segment == DATAPACKS_FOLDER
        || ContentKind::ALL
            .iter()
            .any(|kind| kind.pack_folder() == segment)
}

fn is_walkable(folder: &str) -> bool {
    !folder.is_empty()
        && folder.split('/').all(|segment| {
            !segment.starts_with('.') && !is_content_folder(segment)
        })
}

fn without_nested(roots: BTreeSet<String>) -> Vec<String> {
    roots
        .iter()
        .filter(|root| {
            !roots.iter().any(|other| {
                other != *root && root.starts_with(&format!("{other}/"))
            })
        })
        .cloned()
        .collect()
}

pub fn scope_for(baseline: &Snapshot) -> FileScope {
    scope_for_all(&[baseline])
}

/// Whether a walk of one of `roots` lists `path`, so that asking for the file
/// on its own would only find it a second time.
fn is_walked(path: &str, roots: &[String]) -> bool {
    roots.iter().any(|root| {
        path.strip_prefix(root.as_str())
            .and_then(|rest| rest.strip_prefix('/'))
            .is_some_and(|rest| {
                rest.split('/').all(|segment| !segment.starts_with('.'))
                    && rest.matches('/').count() <= MAX_WALK_DEPTH
            })
    })
}

pub fn scope_for_all(snapshots: &[&Snapshot]) -> FileScope {
    let mut roots: BTreeSet<String> = ALWAYS_TRACKED_ROOTS
        .iter()
        .map(|root| (*root).to_owned())
        .collect();
    let mut paths = BTreeSet::new();
    for snapshot in snapshots {
        for path in snapshot.files.keys() {
            if let Some((folder, _)) = path.rsplit_once('/')
                && is_walkable(folder)
            {
                roots.insert(folder.to_owned());
            }
            paths.insert(path.clone());
        }
    }
    let roots = without_nested(roots);
    paths.retain(|path| !is_walked(path, &roots));
    FileScope { paths, roots }
}

fn unreadable_item(stat: &FileStat, baseline: Option<&FileItem>) -> FileItem {
    match baseline.filter(|file| file.size == stat.size) {
        Some(file) => file.clone(),
        None => FileItem::opaque(format!("size-{}", stat.size), stat.size),
    }
}

/// Whether `stat` is the file `known` was recorded for: the server gave it the
/// same size and time when it was written.
fn is_unchanged(known: &FileItem, stat: &FileStat) -> bool {
    known.size == stat.size
        && stat.modified.is_some()
        && known.modified == stat.modified
}

/// The item of a file that is still the one `known` was recorded for.
fn unchanged_item(known: &FileItem, stat: &FileStat) -> FileItem {
    FileItem {
        modified: stat.modified,
        origin: FileOrigin::Pack,
        ..known.clone()
    }
}

pub(crate) fn file_item(
    stat: &FileStat,
    read: FileRead,
    baseline: Option<&FileItem>,
) -> Option<FileItem> {
    let mut item = match read {
        FileRead::Text(text) if text.len() <= MAX_TEXT_BYTES => {
            FileItem::from_text(&text)
        }
        FileRead::Text(text) => {
            FileItem::opaque(hash_bytes(text.as_bytes()), text.len() as u64)
        }
        FileRead::Binary { sha512, size } => FileItem::opaque(sha512, size),
        FileRead::TooLarge { .. } => unreadable_item(stat, baseline),
        FileRead::Missing => return None,
    };
    item.side = baseline.map_or(Side::Both, |file| file.side);
    item.modified = stat.modified;
    Some(item)
}

pub async fn collect_mine(
    workspace: &dyn Workspace,
    baseline: &Snapshot,
) -> crate::Result<Mine> {
    collect_mine_against(workspace, baseline, &[]).await
}

pub async fn collect_mine_against(
    workspace: &dyn Workspace,
    baseline: &Snapshot,
    others: &[&Snapshot],
) -> crate::Result<Mine> {
    let mut snapshots = vec![baseline];
    snapshots.extend_from_slice(others);
    let scope = scope_for_all(&snapshots);
    let mut stats = workspace.files(&scope).await?;
    stats.sort_by(|a, b| a.path.cmp(&b.path));
    stats.dedup_by(|a, b| a.path == b.path);
    if stats.len() > MAX_TRACKED_FILES {
        tracing::warn!(
            files = stats.len(),
            limit = MAX_TRACKED_FILES,
            "the server has more files than customizations track"
        );
        stats.truncate(MAX_TRACKED_FILES);
    }

    let mut budget = MAX_READ_BYTES_PER_RECONCILE;
    let mut mine = Mine::default();
    let mut to_read = Vec::new();
    for stat in stats {
        if let Some(known) = baseline
            .files
            .get(&stat.path)
            .filter(|known| is_unchanged(known, &stat))
        {
            mine.insert_file(stat.path.clone(), unchanged_item(known, &stat));
            continue;
        }
        if stat.size > MAX_BINARY_HASH_BYTES || stat.size > budget {
            let known = baseline.files.get(&stat.path);
            mine.insert_file(
                stat.path.clone(),
                FileItem {
                    side: known.map_or(Side::Both, |file| file.side),
                    modified: stat.modified,
                    ..unreadable_item(&stat, known)
                },
            );
        } else {
            budget -= stat.size;
            to_read.push(stat);
        }
    }

    let mut reads = stream::iter(to_read)
        .map(|stat| async move {
            let read = workspace.read(&stat, MAX_BINARY_HASH_BYTES).await;
            (stat, read)
        })
        .buffered(READ_CONCURRENCY);
    while let Some((stat, read)) = reads.next().await {
        let known = baseline.files.get(&stat.path);
        if let Some(item) = file_item(&stat, read?, known) {
            mine.insert_file(stat.path, item);
        }
    }
    drop(reads);

    for item in workspace.content().await? {
        mine.insert_content(item);
    }
    align_content(&snapshots, &mut mine);
    Ok(mine)
}

pub fn align_content(snapshots: &[&Snapshot], mine: &mut Mine) {
    let strangers: Vec<ContentId> = mine
        .content
        .keys()
        .filter(|id| {
            !snapshots
                .iter()
                .any(|snapshot| snapshot.content.contains_key(id))
        })
        .cloned()
        .collect();
    for id in strangers {
        for snapshot in snapshots {
            if align_one(snapshot, &id, mine) {
                break;
            }
        }
    }
}

/// Gives `item` the project and version `base` names, so that one file is
/// the same piece of content whichever site identified it.
fn take_identity(item: &mut ContentItem, base: &ContentItem) {
    item.project_id.clone_from(&base.project_id);
    item.version_id.clone_from(&base.version_id);
    item.version_label.clone_from(&base.version_label);
    item.source = base.source;
}

fn align_one(baseline: &Snapshot, id: &ContentId, mine: &mut Mine) -> bool {
    let Some(item) = mine.content.get(id) else {
        return false;
    };
    let Some(base) = baseline
        .content
        .values()
        .find(|base| base.kind == item.kind && base.path == item.path)
    else {
        return false;
    };
    if mine.content.contains_key(&base.id()) {
        return false;
    }
    let mut aligned = item.clone();
    let same_bytes = (base.sha1.is_some() && base.sha1 == item.sha1)
        || (base.sha512.is_some() && base.sha512 == item.sha512);
    match (&base.project_id, &item.project_id) {
        (None, _) => {
            aligned.project_id = None;
            aligned.version_id = None;
            aligned.version_label = None;
            aligned.source = None;
        }
        (Some(_), None) if base.unavailable || same_bytes => {
            take_identity(&mut aligned, base);
        }
        (Some(_), Some(_)) if same_bytes => take_identity(&mut aligned, base),
        (Some(_), _) => return false,
    }
    mine.content.remove(id);
    mine.insert_content(aligned);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modpack_history::model::{
        ContentItem, ContentSource, PackVersionInfo,
    };
    use crate::modpack_history::testing::FakeWorkspace;
    use crate::modpack_history::workspace::BaseEffect;

    const EFFECT: BaseEffect = BaseEffect {
        overwrites_pack_files: true,
        removes_old_pack_files: false,
    };

    fn baseline() -> Snapshot {
        let mut snapshot = Snapshot::new(PackVersionInfo::new("v1"));
        snapshot.insert_file("config/a.toml", FileItem::from_text("a = 1\n"));
        snapshot.insert_file("scripts/x.zs", FileItem::from_text("x\n"));
        snapshot.insert_file("mods/sub/y.zs", FileItem::from_text("y\n"));
        snapshot.insert_file("config/deep/b.json", FileItem::from_text("{}"));
        snapshot.insert_file("options.txt", FileItem::from_text("fov:70\n"));
        snapshot.insert_file(".hidden/z.txt", FileItem::from_text("z\n"));
        snapshot
    }

    #[test]
    fn the_scope_has_the_baseline_files_and_the_folders_that_are_safe_to_walk()
    {
        let scope = scope_for(&baseline());
        assert_eq!(
            scope.roots,
            ["config", "defaultconfigs", "kubejs", "scripts"]
        );
        assert!(scope.paths.contains("options.txt"));
        assert!(scope.paths.contains("mods/sub/y.zs"));
        assert!(scope.paths.contains(".hidden/z.txt"));
        assert_eq!(scope.paths.len(), 3);
    }

    #[tokio::test]
    async fn new_files_in_tracked_folders_are_found_and_other_new_files_are_not()
     {
        let workspace = FakeWorkspace::new(EFFECT)
            .with_file("config/a.toml", b"a = 2\n")
            .with_file("config/new.toml", b"n = 1\n")
            .with_file("kubejs/server_scripts/s.js", b"//\n")
            .with_file("saves/world/level.dat", &[0, 1, 2])
            .with_file("logs/latest.log", b"log\n")
            .with_file("options.txt", b"fov:70\n");
        let mine = collect_mine(&workspace, &baseline()).await.unwrap();
        let paths: Vec<&str> = mine.files.keys().map(String::as_str).collect();
        assert_eq!(
            paths,
            [
                "config/a.toml",
                "config/new.toml",
                "kubejs/server_scripts/s.js",
                "options.txt"
            ]
        );
        assert_eq!(
            mine.files["config/a.toml"].text.as_deref(),
            Some("a = 2\n")
        );
    }

    #[tokio::test]
    async fn a_file_with_the_size_and_time_that_were_recorded_is_not_read() {
        let mut base = Snapshot::new(PackVersionInfo::new("v1"));
        for (path, text, modified) in [
            ("config/same.toml", "a = 1\n", Some(7)),
            ("config/touched.toml", "b = 1\n", Some(7)),
            ("config/unrecorded.toml", "c = 1\n", None),
            ("config/resized.toml", "d = 1\n", Some(7)),
        ] {
            let mut item = FileItem::from_text(text);
            item.modified = modified;
            base.insert_file(path, item);
        }
        let workspace = FakeWorkspace::new(EFFECT)
            .with_file_modified("config/same.toml", b"a = 1\n", 7)
            .with_file_modified("config/touched.toml", b"b = 2\n", 9)
            .with_file_modified("config/unrecorded.toml", b"c = 1\n", 7)
            .with_file_modified("config/resized.toml", b"d = 1\nmore\n", 7);

        let mine = collect_mine(&workspace, &base).await.unwrap();

        let mut reads = workspace.reads();
        reads.sort();
        assert_eq!(
            reads,
            [
                "config/resized.toml",
                "config/touched.toml",
                "config/unrecorded.toml"
            ]
        );
        assert_eq!(
            mine.files["config/same.toml"].text.as_deref(),
            Some("a = 1\n")
        );
        assert_eq!(mine.files["config/same.toml"].modified, Some(7));
        assert_eq!(
            mine.files["config/touched.toml"].text.as_deref(),
            Some("b = 2\n")
        );
    }

    #[tokio::test]
    async fn binary_and_large_files_are_compared_by_hash_or_size() {
        let mut base = Snapshot::new(PackVersionInfo::new("v1"));
        let blob = [0_u8, 159, 146, 150];
        base.insert_file(
            "config/blob.dat",
            FileItem::opaque(hash_bytes(&blob), 4),
        );
        let big = vec![b'a'; MAX_TEXT_BYTES + 5];
        base.insert_file(
            "config/big.txt",
            FileItem::opaque(hash_bytes(&big), big.len() as u64),
        );
        let workspace = FakeWorkspace::new(EFFECT)
            .with_file("config/blob.dat", &blob)
            .with_file("config/big.txt", &big);
        let mine = collect_mine(&workspace, &base).await.unwrap();
        assert_eq!(mine.files["config/blob.dat"], {
            let mut item = FileItem::opaque(hash_bytes(&blob), 4);
            item.modified = Some(1);
            item
        });
        assert_eq!(mine.files["config/big.txt"].text, None);
        assert_eq!(mine.files["config/big.txt"].sha512, hash_bytes(&big));

        let huge =
            vec![b'b'; usize::try_from(MAX_BINARY_HASH_BYTES).unwrap() + 1];
        let mut base = Snapshot::new(PackVersionInfo::new("v1"));
        base.insert_file(
            "config/huge.bin",
            FileItem::opaque("pack-hash", huge.len() as u64),
        );
        let workspace =
            FakeWorkspace::new(EFFECT).with_file("config/huge.bin", &huge);
        let mine = collect_mine(&workspace, &base).await.unwrap();
        assert_eq!(mine.files["config/huge.bin"].sha512, "pack-hash");
        let workspace = FakeWorkspace::new(EFFECT)
            .with_file("config/huge.bin", &huge[..huge.len() - 1])
            .with_file("config/other.bin", &huge);
        let mine = collect_mine(&workspace, &base).await.unwrap();
        assert_ne!(mine.files["config/huge.bin"].sha512, "pack-hash");
        assert_eq!(
            mine.files["config/other.bin"].sha512,
            format!("size-{}", huge.len())
        );
    }

    fn content(path: &str, project: Option<&str>, sha1: &str) -> ContentItem {
        let mut item = ContentItem::new(path, ContentKind::Mod);
        item.project_id = project.map(str::to_owned);
        item.version_id = project.map(|_| "v-live".to_owned());
        item.source = project.map(|_| ContentSource::Modrinth);
        item.sha1 = Some(sha1.to_owned());
        item
    }

    #[test]
    fn content_is_matched_to_the_baseline_by_path_and_file() {
        let mut base = Snapshot::new(PackVersionInfo::new("v1"));
        base.insert_content(content("mods/plain.jar", None, "s1"));
        let mut known = content("mods/known.jar", Some("P"), "s2");
        known.version_id = Some("v-pack".to_owned());
        base.insert_content(known);
        let mut manual = content("mods/manual.jar", Some("cf:9"), "s3");
        manual.unavailable = true;
        base.insert_content(manual);
        base.insert_content(content("mods/changed.jar", Some("Q"), "s4"));

        let mut mine = Mine::default();
        mine.insert_content(content("mods/plain.jar", Some("X"), "s1"));
        mine.insert_content(content("mods/known.jar", None, "s2"));
        mine.insert_content(content("mods/manual.jar", None, "any"));
        mine.insert_content(content("mods/changed.jar", None, "other"));
        mine.insert_content(content("mods/new.jar", None, "s5"));
        align_content(&[&base], &mut mine);

        let find = |path: &str| {
            mine.content
                .values()
                .find(|item| item.path == path)
                .unwrap()
                .clone()
        };
        assert_eq!(find("mods/plain.jar").project_id, None);
        assert_eq!(find("mods/plain.jar").version_id, None);
        let known = find("mods/known.jar");
        assert_eq!(known.project_id.as_deref(), Some("P"));
        assert_eq!(known.version_id.as_deref(), Some("v-pack"));
        assert_eq!(find("mods/manual.jar").project_id.as_deref(), Some("cf:9"));
        assert_eq!(find("mods/changed.jar").project_id, None);
        assert_eq!(find("mods/new.jar").project_id, None);
        assert!(mine.content.iter().all(|(id, item)| *id == item.id()));
    }

    #[test]
    fn a_file_identified_on_another_site_is_the_content_the_baseline_names() {
        let mut base = Snapshot::new(PackVersionInfo::new("v1"));
        let mut curseforge = content("mods/shared.jar", Some("cf:1"), "s1");
        curseforge.source = Some(ContentSource::Curseforge);
        curseforge.version_id = Some("cf:11".to_owned());
        base.insert_content(curseforge);
        base.insert_content(content("mods/replaced.jar", Some("cf:2"), "s2"));

        let mut mine = Mine::default();
        mine.insert_content(content("mods/shared.jar", Some("MODRINTH"), "s1"));
        mine.insert_content(content(
            "mods/replaced.jar",
            Some("OTHER"),
            "different",
        ));
        align_content(&[&base], &mut mine);

        let find = |path: &str| {
            mine.content
                .values()
                .find(|item| item.path == path)
                .unwrap()
                .clone()
        };
        let shared = find("mods/shared.jar");
        assert_eq!(shared.project_id.as_deref(), Some("cf:1"));
        assert_eq!(shared.version_id.as_deref(), Some("cf:11"));
        assert_eq!(shared.source, Some(ContentSource::Curseforge));
        assert_eq!(
            find("mods/replaced.jar").project_id.as_deref(),
            Some("OTHER")
        );
        let records = crate::modpack_history::journal::derive(&base, &mine);
        assert!(
            records
                .iter()
                .all(|record| !record.target_key.contains("shared.jar")
                    && !record.target_key.contains("cf:1"))
        );
    }

    #[tokio::test]
    async fn a_pack_of_hundreds_of_mods_identified_elsewhere_has_no_changes() {
        let mut base = Snapshot::new(PackVersionInfo::new("v1"));
        let mut workspace = FakeWorkspace::new(EFFECT);
        for position in 0..600 {
            let path = format!("mods/mod-{position}.jar");
            let sha1 = format!("sha-{position}");
            let mut listed =
                content(&path, Some(&format!("cf:{position}")), &sha1);
            listed.source = Some(ContentSource::Curseforge);
            base.insert_content(listed);
            workspace = workspace.with_content(content(
                &path,
                Some(&format!("P{position}")),
                &sha1,
            ));
        }

        let mine = collect_mine(&workspace, &base).await.unwrap();

        assert_eq!(mine.content.len(), 600);
        assert!(
            crate::modpack_history::journal::derive(&base, &mine).is_empty()
        );
    }
}
