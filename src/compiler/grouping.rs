use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use super::raw_notes::{collect_markdown_paths, normalize_key, split_frontmatter, Frontmatter, RawNote};
use super::types::CompileError;

pub struct ProjectContext {
    pub vault_dir: PathBuf,
    pub project: String,
    pub group_key: String,
    pub group_reason: String,
    pub notes: Vec<RawNote>,
    pub existing_wiki_path: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct SkippedCompileGroup {
    pub project: String,
    pub reason: String,
    pub notes: Vec<RawNote>,
}

#[derive(Debug, Clone, Default)]
pub struct KnowledgeStructure {
    pub wiki_pages: Vec<WikiPageInfo>,
    pub projects: BTreeSet<String>,
    pub tags: BTreeSet<String>,
}

#[derive(Debug, Clone)]
pub struct WikiPageInfo {
    pub path: PathBuf,
    pub stem: String,
    pub title: String,
    pub project: Option<String>,
    pub tags: Vec<String>,
}

#[derive(Debug)]
struct SelectedGroup {
    key: String,
    project: String,
    reason: String,
    existing_wiki_path: Option<PathBuf>,
}

pub fn collect_knowledge_structure(vault_dir: &Path) -> Result<KnowledgeStructure, CompileError> {
    let wiki_dir = vault_dir.join("wiki");
    if !wiki_dir.is_dir() {
        return Ok(KnowledgeStructure::default());
    }

    let mut paths = Vec::new();
    collect_markdown_paths(&wiki_dir, &mut paths)?;
    paths.sort();

    let mut structure = KnowledgeStructure::default();
    for path in paths {
        let content = fs::read_to_string(&path)?;
        let (frontmatter, body) = split_frontmatter(&content);
        let parsed = frontmatter
            .and_then(|yaml| serde_yaml::from_str::<Frontmatter>(yaml).ok())
            .unwrap_or_default();
        let stem = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().to_string())
            .unwrap_or_else(|| "untitled".to_string());
        let title = parsed
            .title
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| first_markdown_heading(body).unwrap_or_else(|| stem.clone()));
        let project = parsed.project.filter(|value| !value.trim().is_empty());
        let tags = parsed.tags.unwrap_or_default();

        if let Some(project) = &project {
            structure.projects.insert(normalize_key(project));
        }
        for tag in &tags {
            structure.tags.insert(normalize_key(tag));
        }
        structure.wiki_pages.push(WikiPageInfo {
            path,
            stem,
            title,
            project,
            tags,
        });
    }

    Ok(structure)
}

fn first_markdown_heading(body: &str) -> Option<String> {
    body.lines()
        .find_map(|line| line.strip_prefix("# "))
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(ToString::to_string)
}

pub fn group_notes(
    notes: Vec<RawNote>,
    vault_dir: &Path,
    structure: &KnowledgeStructure,
) -> (Vec<ProjectContext>, Vec<SkippedCompileGroup>) {
    let mut raw_tag_counts: BTreeMap<String, usize> = BTreeMap::new();
    for note in &notes {
        for tag in &note.tags {
            *raw_tag_counts.entry(normalize_key(tag)).or_default() += 1;
        }
    }

    let mut groups: BTreeMap<String, (String, String, Option<PathBuf>, Vec<RawNote>)> =
        BTreeMap::new();
    let mut skipped: Vec<SkippedCompileGroup> = Vec::new();

    for note in notes {
        match select_group(&note, structure, &raw_tag_counts) {
            Some(group) => groups
                .entry(group.key)
                .or_insert_with(|| {
                    (
                        group.project,
                        group.reason,
                        group.existing_wiki_path,
                        Vec::new(),
                    )
                })
                .3
                .push(note),
            None => skipped.push(SkippedCompileGroup {
                project: note.project.clone(),
                reason: "no matching project, existing wiki, or stable tag".to_string(),
                notes: vec![note],
            }),
        }
    }

    let contexts = groups
        .into_iter()
        .map(
            |(group_key, (project, group_reason, existing_wiki_path, notes))| ProjectContext {
                vault_dir: vault_dir.to_path_buf(),
                project,
                group_key,
                group_reason,
                notes,
                existing_wiki_path,
            },
        )
        .collect();

    (contexts, skipped)
}

fn select_group(
    note: &RawNote,
    structure: &KnowledgeStructure,
    raw_tag_counts: &BTreeMap<String, usize>,
) -> Option<SelectedGroup> {
    if note.explicit_project || note.project != "inbox" {
        return Some(SelectedGroup {
            key: format!("project:{}", normalize_key(&note.project)),
            project: note.project.clone(),
            reason: "matched project".to_string(),
            existing_wiki_path: None,
        });
    }

    if let Some(page) = match_existing_wiki(note, structure) {
        return Some(SelectedGroup {
            key: format!("wiki:{}", normalize_key(&page.stem)),
            project: page.project.clone().unwrap_or_else(|| page.stem.clone()),
            reason: format!("matched existing wiki {}", page.stem),
            existing_wiki_path: Some(page.path.clone()),
        });
    }

    if let Some(tag) = stable_tag(note, structure, raw_tag_counts) {
        return Some(SelectedGroup {
            key: format!("tag:{}", normalize_key(tag)),
            project: tag.to_string(),
            reason: format!("matched stable tag {tag}"),
            existing_wiki_path: None,
        });
    }

    None
}

fn match_existing_wiki<'a>(
    note: &RawNote,
    structure: &'a KnowledgeStructure,
) -> Option<&'a WikiPageInfo> {
    let note_title = normalize_key(&note.title);
    let note_tags = note
        .tags
        .iter()
        .map(|tag| normalize_key(tag))
        .collect::<BTreeSet<_>>();

    structure.wiki_pages.iter().find(|page| {
        page.project
            .as_ref()
            .is_some_and(|project| normalize_key(project) == normalize_key(&note.project))
            || normalize_key(&page.stem) == note_title
            || normalize_key(&page.title) == note_title
            || page
                .tags
                .iter()
                .map(|tag| normalize_key(tag))
                .any(|tag| note_tags.contains(&tag))
    })
}

fn stable_tag<'a>(
    note: &'a RawNote,
    structure: &KnowledgeStructure,
    raw_tag_counts: &BTreeMap<String, usize>,
) -> Option<&'a str> {
    note.tags.iter().find_map(|tag| {
        let normalized = normalize_key(tag);
        let exists_in_wiki = structure.tags.contains(&normalized);
        let appears_more_than_once = raw_tag_counts.get(&normalized).copied().unwrap_or(0) > 1;
        (exists_in_wiki || appears_more_than_once).then_some(tag.as_str())
    })
}
