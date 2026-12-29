use super::*;

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    fn next_u64(&mut self) -> u64 {
        let mut value = self.0;
        value ^= value << 13;
        value ^= value >> 7;
        value ^= value << 17;
        self.0 = value;
        value
    }

    fn below(&mut self, limit: usize) -> usize {
        if limit == 0 {
            0
        } else {
            (self.next_u64() % limit as u64) as usize
        }
    }

    fn pick<'a, T>(&mut self, values: &'a [T]) -> &'a T {
        &values[self.below(values.len())]
    }

    fn text(&mut self, alphabet: &[char], max_len: usize) -> String {
        let length = self.below(max_len + 1);
        (0..length)
            .map(|_| *self.pick(alphabet))
            .collect::<String>()
    }
}

fn temp_vault(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "vaultlite-prop-{}-{}-{}",
        name,
        process::id(),
        session_token()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path.canonicalize().unwrap()
}

fn ready_state(root: &Path) -> Arc<AppState> {
    let token = "test-token".to_string();
    let config_json = UiConfig::default().to_json_with("Test", &token);
    let state = empty_app_state(root.to_path_buf(), None, token, config_json);
    assert!(rebuild_snapshot(&state, false, true));
    state
}

fn parse_json(value: &str) -> serde_yaml::Value {
    serde_yaml::from_str(value).expect("response should be valid JSON/YAML")
}

fn html_unescape(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    let mut index = 0usize;
    'outer: while index < value.len() {
        let rest = &value[index..];
        for (entity, character) in [
            ("&amp;", '&'),
            ("&lt;", '<'),
            ("&gt;", '>'),
            ("&quot;", '"'),
        ] {
            if rest.starts_with(entity) {
                output.push(character);
                index += entity.len();
                continue 'outer;
            }
        }
        let character = rest.chars().next().unwrap();
        output.push(character);
        index += character.len_utf8();
    }
    output
}

fn create_file(root: &Path, relative: &str, bytes: &[u8]) -> PathBuf {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(&path, bytes).unwrap();
    path
}

#[test]
fn property_encoded_paths_round_trip_and_safe_join_confines_paths() {
    let alphabet: Vec<char> = "abcXYZ019 ._-/\u{00e9}\u{4e2d}\u{1f600}?%#\\"
        .chars()
        .collect();
    let mut rng = Rng::new(0x51A7_E011);
    for _ in 0..256 {
        let raw = rng.text(&alphabet, 24);
        let encoded = url_path(&raw);
        assert!(encoded
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '%'));
        let decoded = percent_decode_str(&encoded).decode_utf8().unwrap();
        assert_eq!(decoded.as_ref(), raw);
    }

    let root = temp_vault("prop-safejoin");
    let names = [
        "Note.md",
        "Folder/Deep Note.md",
        "Café 中.md",
        "dotted.name.md",
        "UPPER.PNG",
    ];
    for name in names {
        create_file(&root, name, b"content");
    }
    for name in names {
        let encoded = url_path(&normalized_rel(Path::new(name)));
        let joined = safe_join(&root, &encoded).unwrap_or_else(|| panic!("missing {name}"));
        assert_eq!(joined, root.join(name).canonicalize().unwrap());
    }

    for _ in 0..128 {
        let name = rng.text(&alphabet, 16);
        for raw in [
            format!("/{name}"),
            format!("%2F{name}"),
            format!("\\{name}"),
            format!("%5C{name}"),
            format!("../{name}"),
            format!("%2e%2e%2f{name}"),
            format!("{name}%00"),
        ] {
            if let Some(joined) = safe_join(&root, &raw) {
                assert!(joined.starts_with(&root), "escaped root via {raw:?}");
            }
        }
    }
    for absolute in [
        "/Note.md",
        "%2FNote.md",
        "\\Note.md",
        "%5CNote.md",
        "../outside",
        "%2e%2e%2foutside",
        "Folder/%2e%2e/Note.md",
        "%FF",
        "Note%00.md",
    ] {
        assert!(safe_join(&root, absolute).is_none(), "accepted {absolute}");
    }

    let outside = temp_vault("prop-outside");
    create_file(&outside, "secret.txt", b"secret");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(outside.join("secret.txt"), root.join("escape.txt")).unwrap();
        assert!(safe_join(&root, "escape.txt").is_none());
    }
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&outside);
}

#[test]
fn property_html_and_json_escaping_round_trip_without_raw_markup() {
    let alphabet: Vec<char> = "ab<>&\"'\\\n\r\t\u{0000}\u{001f}\u{007f}é中😀"
        .chars()
        .collect();
    let mut rng = Rng::new(0xE5C4_9E12);
    for _ in 0..256 {
        let raw = rng.text(&alphabet, 32);
        let escaped = esc(&raw);
        assert!(!escaped.contains(['<', '>', '"']));
        assert_eq!(html_unescape(&escaped), raw);

        let json = config::json_escape(&raw);
        assert!(!json
            .chars()
            .any(|character| matches!(character, '<' | '>' | '&') || character.is_control()));
        let decoded: String = serde_yaml::from_str(&format!("\"{json}\"")).unwrap();
        assert_eq!(decoded, raw);
    }

    let config = UiConfig::default().to_json_with("Vault <\"&>", "token<>&");
    let parsed = parse_json(&config);
    assert_eq!(
        parsed.get("vaultName").and_then(serde_yaml::Value::as_str),
        Some("Vault <\"&>")
    );
    assert_eq!(
        parsed.get("token").and_then(serde_yaml::Value::as_str),
        Some("token<>&")
    );
    assert!(!config.contains("</script"));
}

#[test]
fn property_markdown_destinations_and_rewriting_preserve_spaced_paths() {
    let alphabet: Vec<char> = "abcXYZ019 .-_\u{00e9}".chars().collect();
    let markdown_alphabet: Vec<char> = "ab[]()<>\"'\\\n \u{00e9}".chars().collect();
    let mut rng = Rng::new(0x3D35_7711);
    for _ in 0..256 {
        let name = rng.text(&alphabet, 18).trim().to_string();
        let name = if name.is_empty() {
            "Note".to_string()
        } else {
            name
        };
        assert_eq!(markdown_destination(&name), name);
        assert_eq!(markdown_destination(&format!("<{name}>")), name);
        assert_eq!(markdown_destination(&format!("{name} \"title\"")), name);
        assert_eq!(markdown_destination(&format!("{name} 'title'")), name);
        assert_eq!(markdown_destination(&format!("{name} (title)")), name);
        assert_eq!(
            markdown_destination(&format!("<{} (1)>", name)),
            format!("{name} (1)")
        );
        let random = rng.text(&markdown_alphabet, 32);
        let _ = render_markdown_fragment(&random);
    }

    let root = temp_vault("prop-markdown");
    create_file(&root, "My Note.md", b"# Spaced\n");
    create_file(&root, "Folder Name/Child.md", b"# Child\n");
    let index = VaultIndex::build(&root);
    let source = "[plain](My Note.md)\n\n[title](My Note.md \"Title\")\n\n[angle](<My Note.md>)\n\n[child](Folder Name/Child.md)\n";
    let html = render_note(&root, &index, Path::new("Ref.md"), "Ref", source);
    assert!(html.contains("href=\"/note/My%20Note%2Emd\""));
    assert!(html.contains("href=\"/note/Folder%20Name%2FChild%2Emd\""));
    assert!(html.contains(">plain</a>"));
    assert!(html.contains(">title</a>"));
    assert!(html.contains(">angle</a>"));
    assert!(html.contains(">child</a>"));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn property_dotted_and_spaced_targets_resolve_case_insensitively() {
    let root = temp_vault("prop-resolve");
    let fixed = [
        "Project.v2.md",
        "Release Notes.md",
        "1.04) Wudu (Ablution).md",
        "Café Note.md",
        "Mixed.Case.File.md",
    ];
    for name in fixed {
        create_file(&root, name, b"# note\n");
    }
    create_file(&root, "Folder Name/Diagram.v1.png", b"png");
    let mut rng = Rng::new(0x7317_A11E);
    let name_alphabet: Vec<char> = "abcXYZ019 .-".chars().collect();
    let mut generated = Vec::new();
    for index in 0..16 {
        let stem = format!(
            "Prop{index} {}",
            rng.text(&name_alphabet, 12).trim().trim_matches('.')
        );
        let file = format!("{}.md", stem.trim());
        create_file(&root, &file, b"# generated\n");
        generated.push(file);
    }
    let index = VaultIndex::build(&root);
    for file in fixed
        .iter()
        .copied()
        .chain(generated.iter().map(String::as_str))
    {
        let path = Path::new(file);
        let stem = path.file_stem().unwrap().to_string_lossy().to_string();
        let expected = root.join(file).canonicalize().unwrap();
        for target in [
            stem.clone(),
            format!("{stem}.md"),
            stem.to_uppercase(),
            format!("{}.MD", stem.to_uppercase()),
            format!("../{file}"),
        ] {
            assert_eq!(
                resolve_markdown_target(&root, Path::new("Sub/From.md"), &target, &index),
                Some(expected.clone()),
                "target {target:?} for {file}"
            );
        }
    }
    assert_eq!(
        resolve_embed_target(
            &root,
            Path::new("Folder Name/From.md"),
            "Diagram.v1",
            &index
        ),
        Some(
            root.join("Folder Name/Diagram.v1.png")
                .canonicalize()
                .unwrap()
        )
    );
    assert_eq!(
        resolve_markdown_target(&root, Path::new("From.md"), "Missing.v2", &index),
        None
    );

    let source = "[[Project.v2]]\n\n![[Diagram.v1]]\n";
    let html = render_note(
        &root,
        &index,
        Path::new("Folder Name/Ref.md"),
        "Ref",
        source,
    );
    assert!(html.contains("href=\"/note/Project%2Ev2%2Emd\""));
    assert!(html.contains("src=\"/asset/Folder%20Name%2FDiagram%2Ev1%2Epng\""));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn property_embed_depth_cycles_budget_and_token_text_are_bounded() {
    let root = temp_vault("prop-embed");
    for (case, length) in [3usize, 5, 9, 12, 16].into_iter().enumerate() {
        for index in 0..length {
            let mut source = format!("# Chain {case}-{index}\n\nCHAINBODY{case}-{index}\n",);
            if index + 1 < length {
                source.push_str(&format!("\n![[Chain{case}-{}.md]]\n", index + 1));
            }
            create_file(&root, &format!("Chain{case}-{index}.md"), source.as_bytes());
        }
        let index = VaultIndex::build(&root);
        let source = fs::read_to_string(root.join(format!("Chain{case}-0.md"))).unwrap();
        let html = render_note(
            &root,
            &index,
            &PathBuf::from(format!("Chain{case}-0.md")),
            "Chain",
            &source,
        );
        let visible = length.min(9);
        for body_index in 0..visible {
            assert!(
                html.contains(&format!("CHAINBODY{case}-{body_index}")),
                "missing body {body_index} for chain length {length}"
            );
        }
        if length > 9 {
            assert!(html.contains("Embed depth limit reached"));
            assert!(!html.contains(&format!("CHAINBODY{case}-9")));
        } else {
            assert!(!html.contains("Embed depth limit reached"));
        }
        assert!(html.matches("class=\"note-embed\"").count() <= MAX_EMBED_DEPTH);
        assert!(html.len() < 256 * 1024);
    }

    create_file(&root, "Self.md", b"# Self\n\nSELFBODY\n\n![[Self.md]]\n");
    create_file(&root, "CycleA.md", b"# A\n\nCYCLEA\n\n![[CycleB.md]]\n");
    create_file(&root, "CycleB.md", b"# B\n\nCYCLEB\n\n![[CycleC.md]]\n");
    create_file(&root, "CycleC.md", b"# C\n\nCYCLEC\n\n![[CycleA.md]]\n");
    let index = VaultIndex::build(&root);
    for (file, marker) in [("Self.md", "SELFBODY"), ("CycleA.md", "CYCLEA")] {
        let source = fs::read_to_string(root.join(file)).unwrap();
        let html = render_note(&root, &index, Path::new(file), file, &source);
        assert!(html.contains(marker));
        assert!(html.contains("Recursive embed stopped"));
        assert!(html.len() < 64 * 1024);
        assert!(html.matches("class=\"note-embed\"").count() <= MAX_EMBED_DEPTH);
    }

    for index in 1..=5 {
        let content = format!("BIG{index}").repeat(225_000);
        create_file(&root, &format!("Big{index}.md"), content.as_bytes());
    }
    let index = VaultIndex::build(&root);
    let source = "![[Big1.md]]\n\n![[Big2.md]]\n\n![[Big3.md]]\n\n![[Big4.md]]\n\n![[Big5.md]]\n";
    let html = render_note(&root, &index, Path::new("Budget.md"), "Budget", source);
    assert!(html.contains("Embed size limit reached"));
    assert_eq!(html.matches("class=\"note-embed\"").count(), 4);
    assert!(html.len() < 8 * 1024 * 1024);

    create_file(&root, "Other.md", b"# Other\n\nOTHERBODY\n");
    let index = VaultIndex::build(&root);
    let collision_source =
        "Literal patterns: VLXEMBEDX1X and VLXEMBEDX2X and VLXEMBEDdeadbeefX1X\n\n![[Other.md]]\n";
    let html = render_note(
        &root,
        &index,
        Path::new("Collision.md"),
        "Collision",
        collision_source,
    );
    for literal in ["VLXEMBEDX1X", "VLXEMBEDX2X", "VLXEMBEDdeadbeefX1X"] {
        assert!(
            html.contains(literal),
            "literal token text {literal} was lost"
        );
    }
    assert!(html.contains("OTHERBODY"));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn property_heading_sections_slugs_and_toc_ids_are_consistent() {
    let mut rng = Rng::new(0x4507_1234);
    let slug_alphabet: Vec<char> = "abcXYZ019 -_.,!?\u{00e9}\u{4e2d}".chars().collect();
    for _ in 0..256 {
        let raw = rng.text(&slug_alphabet, 32);
        let value = slug(&raw);
        assert!(value
            .chars()
            .all(|character| character.is_alphanumeric() || character == '-'));
        assert!(!value.starts_with('-'));
        assert!(!value.ends_with('-'));
        assert!(!value.contains("--"));
        assert_eq!(heading_anchor(&format!("Note#{raw}")), format!("#{value}"));
    }

    let root = temp_vault("prop-heading");
    let tree = [
        (1, "Intro", "MARK0"),
        (2, "Part One", "MARK1"),
        (3, "Child", "MARK2"),
        (2, "Part Two", "MARK3"),
        (1, "Café 中文", "MARK4"),
        (2, "Part One", "MARK5"),
    ];
    let mut source = String::new();
    for (level, title, marker) in tree {
        source.push_str(&format!(
            "{} {}\n\n{} body text.\n\n",
            "#".repeat(level),
            title,
            marker
        ));
    }
    let index = VaultIndex::build(&root);
    let html = render_note(&root, &index, Path::new("Head.md"), "Head", &source);
    let mut heading_ids = Vec::new();
    for piece in html.split("<h").skip(1) {
        if let Some((_, rest)) = piece.split_once(" id=\"") {
            if let Some((id, _)) = rest.split_once('"') {
                heading_ids.push(id.to_string());
            }
        }
    }
    assert_eq!(
        heading_ids,
        vec![
            "intro".to_string(),
            "part-one".to_string(),
            "child".to_string(),
            "part-two".to_string(),
            "café-中文".to_string(),
            "part-one-2".to_string(),
        ]
    );
    let mut toc_ids = Vec::new();
    for piece in html.split("data-id=\"").skip(1) {
        if let Some((id, _)) = piece.split_once('"') {
            toc_ids.push(id.to_string());
        }
    }
    assert_eq!(toc_ids, heading_ids);
    for (position, id) in heading_ids.iter().enumerate() {
        assert!(html.contains(&format!("href=\"#{id}\"")));
        if position > 0 {
            assert_ne!(heading_ids[position - 1], *id);
        }
    }

    for section in [
        ("Intro", "MARK0", true, "MARK1", true, "MARK4", false),
        (
            "Intro#Part One",
            "MARK1",
            true,
            "MARK2",
            true,
            "MARK3",
            false,
        ),
        (
            "Intro#Part One#Child",
            "MARK2",
            true,
            "MARK3",
            false,
            "MARK4",
            false,
        ),
        (
            "Intro#Part Two",
            "MARK3",
            true,
            "MARK4",
            false,
            "MARK5",
            false,
        ),
        (
            "Café 中文#Part One",
            "MARK5",
            true,
            "MARK4",
            false,
            "MARK3",
            false,
        ),
    ] {
        let (path, expected, present, second, second_present, third, third_present) = section;
        let extracted = extract_heading_section(&source, path)
            .unwrap_or_else(|| panic!("missing heading path {path}"));
        assert_eq!(extracted.contains(expected), present, "{path}");
        assert_eq!(extracted.contains(second), second_present, "{path}");
        assert_eq!(extracted.contains(third), third_present, "{path}");
    }

    let setext = "Setext One\n===========\n\nBody one.\n\nSetext Two\n===========\n\nBody two.\n";
    let one = extract_heading_section(setext, "Setext One").unwrap();
    assert!(one.contains("Body one.") && !one.contains("Body two."));
    let two = extract_heading_section(setext, "Setext Two").unwrap();
    assert!(two.contains("Body two.") && !two.contains("Body one."));

    for case in 0..6 {
        let mut markdown = String::new();
        let mut headings: Vec<(usize, String, String)> = Vec::new();
        let mut stack: Vec<(usize, String)> = Vec::new();
        let count = 5 + rng.below(6);
        for index in 0..count {
            let max_level = stack.last().map(|(level, _)| level + 1).unwrap_or(1);
            let level = (1 + rng.below(max_level)).min(6);
            while stack.last().is_some_and(|(open, _)| *open >= level) {
                stack.pop();
            }
            let title = format!("Case{case} Heading{index}");
            stack.push((level, title.clone()));
            headings.push((level, title, format!("CASE{case}MARK{index}")));
        }
        for (level, title, marker) in &headings {
            markdown.push_str(&format!(
                "{} {}\n\n{} text.\n\n",
                "#".repeat(*level),
                title,
                marker
            ));
        }
        let mut paths: Vec<Vec<String>> = Vec::new();
        let mut path_stack: Vec<(usize, String)> = Vec::new();
        for (level, title, _) in &headings {
            while path_stack.last().is_some_and(|(open, _)| open >= level) {
                path_stack.pop();
            }
            path_stack.push((*level, title.clone()));
            paths.push(path_stack.iter().map(|(_, value)| value.clone()).collect());
        }
        for (index, (level, _, _marker)) in headings.iter().enumerate() {
            let end = headings[index + 1..]
                .iter()
                .position(|(next_level, _, _)| *next_level <= *level)
                .map(|offset| index + 1 + offset)
                .unwrap_or(headings.len());
            let path = paths[index].join("#");
            let extracted = extract_heading_section(&markdown, &path)
                .unwrap_or_else(|| panic!("missing generated path {path}"));
            for (other, (_, _, other_marker)) in headings.iter().enumerate() {
                assert_eq!(
                    extracted.contains(other_marker),
                    other >= index && other < end,
                    "case {case} path {path} marker {other_marker}"
                );
            }
        }
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn property_block_references_and_pdf_fragments_render() {
    let root = temp_vault("prop-block");
    let mut blocks = String::new();
    for index in 0..6 {
        blocks.push_str(&format!("BLOCKMARK{index} content. ^blk-{index}\n\n"));
    }
    create_file(&root, "Blocks.md", blocks.as_bytes());
    create_file(&root, "doc.pdf", b"%PDF-1.4");
    for index in 0..6 {
        let id = format!("^blk-{index}");
        let section = extract_block_section(&blocks, &id).unwrap();
        assert!(section.contains(&format!("BLOCKMARK{index}")));
        for other in 0..6 {
            if other != index {
                assert!(!section.contains(&format!("BLOCKMARK{other}")));
            }
        }
    }
    assert_eq!(extract_block_section(&blocks, ""), Some(blocks.as_str()));
    assert_eq!(extract_block_section(&blocks, "^missing"), None);
    assert_eq!(extract_block_section("No marker here\n", "^blk"), None);

    let mut refs = String::new();
    for page in [1u32, 2, 7, 42] {
        refs.push_str(&format!(
            "[[Blocks#^blk-{page_o}]]\n\n![[Blocks#^blk-{page_o}]]\n\n![[doc.pdf#page={page}]]\n\n[[doc.pdf#page={page}|Page {page}]]\n\n",
            page_o = page % 6
        ));
    }
    create_file(&root, "Ref.md", refs.as_bytes());
    let index = VaultIndex::build(&root);
    let blocks_source = fs::read_to_string(root.join("Blocks.md")).unwrap();
    let blocks_html = render_note(
        &root,
        &index,
        Path::new("Blocks.md"),
        "Blocks",
        &blocks_source,
    );
    for index in 0..6 {
        assert!(blocks_html.contains(&format!("id=\"^blk-{index}\"")));
    }
    let refs_html = render_note(&root, &index, Path::new("Ref.md"), "Ref", &refs);
    for page in [1u32, 2, 7, 42] {
        let block = page % 6;
        assert!(refs_html.contains(&format!("href=\"/note/Blocks%2Emd#^blk-{block}\"")));
        assert!(refs_html.contains(&format!("src=\"/media/doc%2Epdf#page={page}\"")));
        assert!(refs_html.contains(&format!("href=\"/file/doc%2Epdf#page={page}\"")));
        assert!(refs_html.contains(&format!(">Page {page}</a>")));
    }
    assert!(!refs_html.contains("BLOCKMARK4"));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn property_obsidian_preprocess_never_rewrites_code_or_panics() {
    let content_alphabet: Vec<char> = "ab=%~^! *._-\u{00e9}".chars().collect();
    let random_alphabet: Vec<char> = "ab=%~^`![]()<>_* \n\r\t\u{00e9}".chars().collect();
    let mut rng = Rng::new(0x0B51_D1A4);
    for index in 0..200 {
        let content = rng.text(&content_alphabet, 28);
        let content = if content.is_empty() {
            "x".to_string()
        } else {
            content
        };
        let source = format!("Before `{content}` after ==Visible{index}== %%hidden{index}%%\n");
        let processed = preprocess_obsidian(&source);
        assert!(
            processed.contains(&format!("`{content}`")),
            "code span was modified: {content:?}"
        );
        assert!(
            processed.contains(&format!("<mark>Visible{index}</mark>")),
            "source: {source:?}\nprocessed: {processed:?}"
        );
        assert!(!processed.contains(&format!("hidden{index}")));
        let random = rng.text(&random_alphabet, 48);
        let _ = preprocess_obsidian(&random);
        let _ = render_markdown_fragment(&random);
    }

    for fence in ["```", "~~~"] {
        let body = "==notmark== %%notcomment%%\ncode line ^codeid\n";
        let source = format!("{fence}lang\n{body}{fence}\n\n==mark== %%gone%%\n");
        let processed = preprocess_obsidian(&source);
        assert!(processed.contains(body));
        assert!(processed.contains("<mark>mark</mark>"));
        assert!(!processed.contains("gone"));
        assert!(!processed.contains("id=\"^codeid\""));
        assert!(!processed.contains("id=\"^blk\""));
    }

    let source = "first %%comment-start\nCOMMENTMIDDLE\ncomment-end%% last\n\nNormal line ^ok-id\n";
    let processed = preprocess_obsidian(source);
    assert!(processed.contains("first"));
    assert!(processed.contains(" last"));
    assert!(!processed.contains("COMMENTMIDDLE"));
    assert!(!processed.contains("comment-start"));
    assert!(!processed.contains("comment-end"));
    assert!(processed.contains("Normal line<span id=\"^ok-id\"></span>"));

    for source in [
        "unclosed %%comment",
        "==open highlight",
        "text ^",
        "`unclosed ==x==",
        "```\nunclosed fence ==x==",
    ] {
        let _ = preprocess_obsidian(source);
        let _ = render_markdown_fragment(source);
    }
}

#[test]
fn property_callouts_and_embeds_keep_following_markdown() {
    let root = temp_vault("prop-callout");
    create_file(&root, "Target.md", b"# Target\n\nTARGETBODY\n");
    create_file(&root, "Embed.md", b"# Embedded Heading\n\nEMBEDBODY\n");
    create_file(&root, "pic.png", b"png");
    let index = VaultIndex::build(&root);
    let kinds = [
        "note", "warning", "tip", "faq", "success", "danger", "quote",
    ];
    for (index_number, kind) in kinds.iter().enumerate() {
        let lazy = format!("LAZYLINE{index_number}");
        let after = format!("AFTERLINE{index_number}");
        let source = format!("> [!{kind}] Title {index_number}\n{lazy}\n\n{after}\n\n[[Target]]\n");
        let html = render_note(&root, &index, Path::new("Note.md"), "Note", &source);
        let callout_start = html.find("class=\"callout").unwrap();
        let after_position = html.find(&after).unwrap();
        let between = &html[callout_start..after_position];
        assert!(
            between.contains(&lazy),
            "lazy line escaped callout for {kind}"
        );
        assert!(between.contains("callout-content"));
        assert!(!between.contains(&after));
        assert!(html.contains(&format!("class=\"callout callout-{kind}\"")));
        assert!(html.contains("href=\"/note/Target%2Emd\""));
    }

    let source = "> [!note]\n> ![[Embed]]\n> [After embed](https://example.com/after)\n\n> [!tip]\n> ![[pic.png]]\n> [After image](https://example.com/image)\n\nAfter callouts.\n";
    let html = render_note(&root, &index, Path::new("Callout.md"), "Callout", source);
    assert!(html.contains("<section class=\"note-embed\">"));
    assert!(html.contains("EMBEDBODY"));
    assert!(html.contains("class=\"vault-image\""));
    assert!(html.contains("href=\"https://example.com/after\""));
    assert!(html.contains("href=\"https://example.com/image\""));
    assert!(!html.contains("![[Embed"));
    assert!(!html.contains("![[pic.png"));
    assert!(!html.contains("href=\"#embedded-heading\""));
    assert!(!html.contains("href=\"#embedded-heading-2\""));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn property_search_ranking_casefold_snippets_and_limits_hold() {
    let root = temp_vault("prop-search");
    create_file(&root, "rankingword.md", b"Body without query term.\n");
    create_file(
        &root,
        "OtherBody.md",
        b"rankingword appears only in this body.\n",
    );
    create_file(&root, "Café.md", "CAFÉ culture and more.\n".as_bytes());
    let boundary_body = format!("{}boundaryword{}", "é".repeat(80), "中".repeat(80));
    create_file(&root, "Unicode.md", boundary_body.as_bytes());
    create_file(
        &root,
        "Script.md",
        b"<script>alert(\"x\")</script> script body\n",
    );
    for index in 0..70 {
        create_file(
            &root,
            &format!("Common{index:02}.md"),
            format!("# Common {index}\n\ncommonword marker{index}\n").as_bytes(),
        );
    }
    let state = ready_state(&root);
    let snapshot = state.snapshot();

    let title_json = search_snapshot_json(&root, &snapshot, "rankingword");
    let parsed = parse_json(&title_json);
    let results = parsed
        .get("results")
        .and_then(serde_yaml::Value::as_sequence)
        .unwrap();
    assert_eq!(
        results[0].get("path").and_then(serde_yaml::Value::as_str),
        Some("rankingword.md")
    );
    assert!(results.iter().any(|item| {
        item.get("path").and_then(serde_yaml::Value::as_str) == Some("OtherBody.md")
    }));

    for query in ["CAFÉ", "café", "CAFé"] {
        let json = search_snapshot_json(&root, &snapshot, query);
        let parsed = parse_json(&json);
        let results = parsed
            .get("results")
            .and_then(serde_yaml::Value::as_sequence)
            .unwrap();
        assert!(results.iter().any(|item| {
            item.get("path").and_then(serde_yaml::Value::as_str) == Some("Café.md")
        }));
    }

    let boundary_json = search_snapshot_json(&root, &snapshot, "BOUNDARYWORD");
    let parsed = parse_json(&boundary_json);
    let results = parsed
        .get("results")
        .and_then(serde_yaml::Value::as_sequence)
        .unwrap();
    let snippet = results[0]
        .get("snippet")
        .and_then(serde_yaml::Value::as_str)
        .unwrap();
    assert!(snippet.contains("boundaryword"));
    assert!(snippet.starts_with('…') || snippet.ends_with('…'));

    let script_json = search_snapshot_json(&root, &snapshot, "script");
    assert!(!script_json.contains("\"<script"));
    let parsed = parse_json(&script_json);
    let results = parsed
        .get("results")
        .and_then(serde_yaml::Value::as_sequence)
        .unwrap();
    assert!(results.iter().any(|item| {
        item.get("snippet")
            .and_then(serde_yaml::Value::as_str)
            .is_some_and(|snippet| snippet.contains("<script>"))
    }));

    let broad_json = search_snapshot_json(&root, &snapshot, "commonword");
    let parsed = parse_json(&broad_json);
    let results = parsed
        .get("results")
        .and_then(serde_yaml::Value::as_sequence)
        .unwrap();
    assert_eq!(results.len(), 60);
    for item in results {
        let path = item
            .get("path")
            .and_then(serde_yaml::Value::as_str)
            .unwrap();
        assert!(path.starts_with("Common"));
        let title = item
            .get("title")
            .and_then(serde_yaml::Value::as_str)
            .unwrap();
        let route = item
            .get("route")
            .and_then(serde_yaml::Value::as_str)
            .unwrap();
        assert!(route.starts_with("/note/"));
        let text = fs::read_to_string(root.join(path)).unwrap().to_lowercase();
        assert!(
            path.to_lowercase().contains("commonword")
                || title.to_lowercase().contains("commonword")
                || text.contains("commonword")
        );
    }

    create_file(&root, "Common00.md", b"# Common 0\n\nuniquenewtoken body\n");
    assert!(rebuild_snapshot(&state, true, false));
    let updated = state.snapshot();
    let old_json = search_snapshot_json(&root, &updated, "commonword");
    let old_parsed = parse_json(&old_json);
    let old_results = old_parsed
        .get("results")
        .and_then(serde_yaml::Value::as_sequence)
        .unwrap();
    assert!(old_results.iter().all(|item| {
        item.get("path").and_then(serde_yaml::Value::as_str) != Some("Common00.md")
    }));
    let new_json = search_snapshot_json(&root, &updated, "uniquenewtoken");
    let new_parsed = parse_json(&new_json);
    let new_results = new_parsed
        .get("results")
        .and_then(serde_yaml::Value::as_sequence)
        .unwrap();
    assert!(new_results.iter().any(|item| {
        item.get("path").and_then(serde_yaml::Value::as_str) == Some("Common00.md")
    }));
    let _ = fs::remove_dir_all(&root);
}

fn assert_snapshot_invariants(root: &Path, snapshot: &VaultSnapshot) {
    let file_count = snapshot.index.files.len();
    assert_eq!(snapshot.stamps.len(), file_count);
    for (&source, targets) in &snapshot.by_source {
        assert!(source < file_count);
        assert!(is_markdown(&snapshot.index.files[source]));
        assert!(targets.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(!targets.contains(&source));
        for &target in targets {
            assert!(target < file_count);
            let reverse = snapshot.by_target.get(&target).expect("reverse edge");
            assert!(reverse.contains(&source));
        }
    }
    for (&target, sources) in &snapshot.by_target {
        assert!(target < file_count);
        assert!(sources.windows(2).all(|pair| pair[0] < pair[1]));
        for &source in sources {
            assert!(source < file_count);
            assert!(snapshot
                .by_source
                .get(&source)
                .is_some_and(|targets| targets.contains(&target)));
        }
    }
    let markdown_count = snapshot
        .index
        .files
        .iter()
        .filter(|path| is_markdown(path))
        .count();
    assert_eq!(snapshot.search.len(), markdown_count);
    for entry in &snapshot.search {
        let path = &snapshot.index.files[entry.file_index];
        assert!(is_markdown(path));
        assert_eq!(entry.body_lower.as_ref(), entry.body.to_lowercase());
        assert_eq!(entry.title_lower.as_ref(), stem_title(path).to_lowercase());
        let relative = path.strip_prefix(root).unwrap();
        assert_eq!(
            entry.path_lower.as_ref(),
            normalized_rel(relative).to_lowercase()
        );
    }
}

fn assert_snapshots_equivalent(left: &VaultSnapshot, right: &VaultSnapshot) {
    assert_eq!(left.index.files, right.index.files);
    assert_eq!(left.by_target, right.by_target);
    assert_eq!(left.by_source, right.by_source);
    assert_eq!(left.search.len(), right.search.len());
    for (a, b) in left.search.iter().zip(&right.search) {
        assert_eq!(a.file_index, b.file_index);
        assert_eq!(a.title_lower, b.title_lower);
        assert_eq!(a.path_lower, b.path_lower);
        assert_eq!(a.body, b.body);
        assert_eq!(a.body_lower, b.body_lower);
    }
}

#[test]
fn property_snapshot_and_save_refresh_match_full_rebuild() {
    let root = temp_vault("prop-snapshot");
    create_file(
        &root,
        "A.md",
        b"[[B]] [[C]] [[Missing]] [[A]] [[B]]\n\n[markdown](D.md)\n",
    );
    create_file(&root, "B.md", b"[[D]]\n");
    create_file(&root, "C.md", b"[[B]]\n");
    create_file(&root, "D.md", b"# D\n");
    let state = ready_state(&root);
    let initial = state.snapshot();
    assert_snapshot_invariants(&root, &initial);
    assert_eq!(initial.revision, 0);

    create_file(&root, "A.md", b"[[D]] [[C]] [[Missing]] [[A]] [[D]]\n");
    refresh_after_save(&state, &root.join("A.md"));
    let saved = state.snapshot();
    assert_eq!(saved.revision, 1);
    assert_snapshot_invariants(&root, &saved);
    assert_snapshots_equivalent(&saved, &ready_state(&root).snapshot());

    create_file(&root, "E.md", b"[[A]] [[E]]\n");
    assert!(rebuild_snapshot(&state, true, false));
    let added = state.snapshot();
    assert_eq!(added.revision, 2);
    assert_snapshot_invariants(&root, &added);
    assert_snapshots_equivalent(&added, &ready_state(&root).snapshot());

    fs::remove_file(root.join("C.md")).unwrap();
    assert!(rebuild_snapshot(&state, true, false));
    let removed = state.snapshot();
    assert_eq!(removed.revision, 3);
    assert_snapshot_invariants(&root, &removed);
    assert_snapshots_equivalent(&removed, &ready_state(&root).snapshot());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn property_note_and_frontmatter_caches_invalidate_and_stay_bounded() {
    let root = temp_vault("prop-cache");
    create_file(&root, "Probe.md", b"# Probe\n\n[[Later]]\n");
    let mut state = ready_state(&root);
    let probe = root.join("Probe.md");
    let (_, before) = cached_note(&state, &probe).unwrap();
    assert!(before.contains("class=\"missing\""));
    create_file(&root, "Later.md", b"# Later\n");
    assert!(rebuild_snapshot(&state, true, false));
    let (_, after_add) = cached_note(&state, &probe).unwrap();
    assert!(after_add.contains("href=\"/note/Later%2Emd\""));
    assert!(!after_add.contains("class=\"missing\""));
    fs::remove_file(root.join("Later.md")).unwrap();
    assert!(rebuild_snapshot(&state, true, false));
    let (_, after_remove) = cached_note(&state, &probe).unwrap();
    assert!(after_remove.contains("class=\"missing\""));

    for index in 0..8 {
        create_file(
            &root,
            &format!("Cached{index}.md"),
            format!("# Cached {index}\n\n{}", "word ".repeat(30)).as_bytes(),
        );
    }
    assert!(rebuild_snapshot(&state, true, false));
    let sample_path = root.join("Cached0.md");
    let (_, sample_html) = cached_note(&state, &sample_path).unwrap();
    let cache_limit = sample_html.len() * 2 + 64;
    {
        let mut cache = state.note_cache.lock().unwrap();
        cache.entries.clear();
        cache.oldest.clear();
        cache.bytes = 0;
    }
    Arc::get_mut(&mut state).unwrap().note_cache_limit = cache_limit;
    for index in 0..8 {
        let path = root.join(format!("Cached{index}.md"));
        let (_, html) = cached_note(&state, &path).unwrap();
        assert!(!html.is_empty());
    }
    {
        let cache = state.note_cache.lock().unwrap();
        assert!(cache.bytes <= cache_limit);
        let sum: usize = cache.entries.values().map(|entry| entry.html.len()).sum();
        assert_eq!(cache.bytes, sum);
        assert!(!cache.entries.is_empty());
        assert!(cache.entries.len() < 8);
    }

    for index in 0..5 {
        create_file(
            &root,
            &format!("Front{index}.md"),
            format!("---\ntitle: Value {index}\n---\nBody\n").as_bytes(),
        );
    }
    let cache = Mutex::new(FrontmatterCache {
        limit: 700,
        ..FrontmatterCache::default()
    });
    for index in 0..5 {
        let path = root.join(format!("Front{index}.md"));
        let metadata = fs::metadata(&path).unwrap();
        let properties =
            cached_frontmatter(&path, &cache, metadata.len(), metadata.modified().ok());
        assert_eq!(properties[0].1, format!("Value {index}"));
    }
    {
        let guard = cache.lock().unwrap();
        assert!(guard.bytes <= guard.limit);
        assert!(guard.entries.len() < 5);
    }
    let changed = root.join("Front4.md");
    create_file(
        &root,
        "Front4.md",
        b"---\ntitle: Changed value\n---\nBody\n",
    );
    let metadata = fs::metadata(&changed).unwrap();
    let properties = cached_frontmatter(&changed, &cache, metadata.len(), metadata.modified().ok());
    assert_eq!(properties[0].1, "Changed value");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn property_range_parser_and_disposition_headers_are_safe() {
    let mut rng = Rng::new(0x0A11_A9E1);
    for _ in 0..256 {
        let total = 1 + rng.below(1000) as u64;
        let start = rng.below(total as usize) as u64;
        let end = start + rng.below((total - start) as usize) as u64;
        assert_eq!(
            parse_range_header(&format!("bytes={start}-{end}"), total),
            Some((start, end))
        );
        assert_eq!(
            parse_range_header(&format!("bytes={start}-"), total),
            Some((start, total - 1))
        );
        let suffix = 1 + rng.below(total as usize) as u64;
        assert_eq!(
            parse_range_header(&format!("bytes=-{suffix}"), total),
            Some((total.saturating_sub(suffix), total - 1))
        );
        assert_eq!(
            parse_range_header(&format!("bytes={start}-{}", total + 50), total),
            Some((start, total - 1))
        );
        for invalid in [
            "bytes=-0".to_string(),
            format!("bytes={total}-{}", total + 1),
            format!("bytes={}-{}", total + 1, total + 2),
            format!("bytes={start}-x"),
            format!("items={start}-{end}"),
            format!("bytes={start}-{end}-1"),
        ] {
            assert_eq!(
                parse_range_header(&invalid, total),
                None,
                "bad range {invalid}"
            );
        }
    }
    assert_eq!(parse_range_header("bytes=0-0", 0), None);
    assert_eq!(parse_range_header("bytes=-1", 0), None);
    assert_eq!(parse_range_header("bytes=5-1", 10), None);

    let alphabet: Vec<char> = "ab.\"'();=%\r\n\t \u{00e9}中😀".chars().collect();
    for _ in 0..256 {
        let mut name = rng.text(&alphabet, 24);
        if name.is_empty() || name == "." || name == ".." {
            name = "download".into();
        }
        let path = Path::new(&name);
        let Some(file_name) = path.file_name().and_then(|value| value.to_str()) else {
            continue;
        };
        let header = attachment_disposition(path);
        assert!(!header.contains('\r'));
        assert!(!header.contains('\n'));
        let rest = header
            .strip_prefix("attachment; filename=\"")
            .expect("fallback filename");
        let (fallback, encoded) = rest.split_once("\"; filename*=UTF-8''").unwrap();
        assert!(!fallback.is_empty());
        assert!(fallback
            .chars()
            .all(|character| character.is_ascii_alphanumeric()
                || matches!(character, '.' | '-' | '_')));
        let decoded = percent_decode_str(encoded).decode_utf8().unwrap();
        assert_eq!(decoded.as_ref(), file_name);
    }
}

#[test]
fn property_archive_filters_and_stored_zip_round_trip() {
    assert_eq!(crc32_update(0, b"123456789"), 0xCBF4_3926);
    let mut rng = Rng::new(0xA4C1_1E55);
    let alphabet: Vec<char> = "abcXYZ019 .-_".chars().collect();
    let mut sample = Vec::new();
    for _ in 0..20 {
        let length = rng.below(512);
        sample.extend((0..length).map(|_| rng.below(256) as u8));
    }
    let mut one_shot = 0u32;
    let mut chunked = 0u32;
    for chunk in sample.chunks(17) {
        one_shot = crc32_update(one_shot, chunk);
    }
    let mut cursor = 0usize;
    while cursor < sample.len() {
        let length = 1 + rng.below(31).min(sample.len() - cursor - 1);
        chunked = crc32_update(chunked, &sample[cursor..cursor + length]);
        cursor += length;
    }
    assert_eq!(one_shot, chunked);

    let root = temp_vault("prop-archive");
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let extensions = ["md", "markdown", "png", "pdf", "txt", "JSON", ""];
    for index in 0..18 {
        let directory = if index % 3 == 0 { "Folder A/" } else { "" };
        let extension = extensions[index % extensions.len()];
        let stem = rng.text(&alphabet, 12);
        let stem = if stem.trim().is_empty() {
            format!("file{index}")
        } else {
            stem.trim().replace(' ', "_")
        };
        let name = if extension.is_empty() {
            format!("{directory}{stem}-{index}")
        } else {
            format!("{directory}{stem}-{index}.{extension}")
        };
        let content: Vec<u8> = (0..rng.below(700)).map(|_| rng.below(256) as u8).collect();
        create_file(&root, &name, &content);
        files.push((name, content));
    }
    for (name, content) in [
        (".obsidian/app.json", b"{}".to_vec()),
        (".hidden/secret.txt", b"secret".to_vec()),
        ("unicode-é中.txt", "unicode content".as_bytes().to_vec()),
        (".vaultlite-tmp-abc", b"temporary".to_vec()),
    ] {
        create_file(&root, name, &content);
        files.push((name.to_string(), content));
    }
    files.sort_by(|left, right| left.0.cmp(&right.0));

    let parse_extensions = |raw: &str| -> HashSet<String> {
        raw.split(|character: char| character == ',' || character.is_whitespace())
            .filter_map(|part| {
                let value = part
                    .trim()
                    .trim_start_matches('*')
                    .trim_start_matches('.')
                    .to_ascii_lowercase();
                (!value.is_empty()).then_some(value)
            })
            .collect()
    };
    let expected = |mode: &str, include: &str, exclude: &str| -> BTreeMap<String, Vec<u8>> {
        let include = parse_extensions(include);
        let exclude = parse_extensions(exclude);
        let include_hidden = mode == "whole"
            || mode == "whole-no-obsidian"
            || (mode == "custom" && include.is_empty());
        files
            .iter()
            .filter(|(name, _)| {
                if name.contains(".vaultlite-tmp-") {
                    return false;
                }
                if mode == "whole-no-obsidian"
                    && name
                        .split('/')
                        .any(|part| part.eq_ignore_ascii_case(".obsidian"))
                {
                    return false;
                }
                let hidden = name.split('/').any(|part| part.starts_with('.'));
                if hidden && !include_hidden {
                    return false;
                }
                let extension = Path::new(name)
                    .extension()
                    .and_then(|value| value.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                match mode {
                    "notes" => matches!(extension.as_str(), "md" | "markdown"),
                    "media" => {
                        !extension.is_empty() && !matches!(extension.as_str(), "md" | "markdown")
                    }
                    "whole" | "whole-no-obsidian" => true,
                    "custom" => {
                        (include.is_empty() || include.contains(&extension))
                            && !exclude.contains(&extension)
                    }
                    _ => unreachable!(),
                }
            })
            .map(|(name, content)| (name.clone(), content.clone()))
            .collect()
    };

    for (mode, include, exclude) in [
        ("notes", "", ""),
        ("media", "", ""),
        ("whole", "", ""),
        ("whole-no-obsidian", "", ""),
        ("custom", "", ""),
        ("custom", "md, png", "png"),
        ("custom", ".JSON, PDF", "json"),
        ("custom", "*.txt", "TXT"),
        ("custom", "", "md markdown"),
    ] {
        let filter = ArchiveFilter::from_request(mode, include, exclude).unwrap();
        let out_dir = temp_vault("prop-archive-out");
        let output = out_dir.join("out.zip");
        let job = Arc::new(Mutex::new(ArchiveJob {
            filename: "out.zip".into(),
            path: output.clone(),
            stage: "scanning".into(),
            files_done: 0,
            files_total: 0,
            bytes_done: 0,
            bytes_total: 0,
            archive_bytes: 0,
            error: None,
            created: SystemTime::now(),
            cancel_requested: false,
        }));
        build_archive(&root, &filter, &output, &job).unwrap();
        let bytes = fs::read(&output).unwrap();
        let entries = read_stored_zip(&bytes);
        let expected_entries = expected(mode, include, exclude);
        assert_eq!(
            entries.len(),
            expected_entries.len(),
            "mode {mode} include {include:?} exclude {exclude:?}"
        );
        for (name, (content, crc)) in &entries {
            let expected_content = expected_entries
                .get(name)
                .unwrap_or_else(|| panic!("unexpected archive entry {name}"));
            assert_eq!(content, expected_content, "content for {name}");
            assert_eq!(*crc, crc32_update(0, content));
        }
        let progress = job.lock().unwrap();
        assert_eq!(progress.stage, "ready");
        assert_eq!(progress.files_done, entries.len() as u64);
        assert_eq!(progress.bytes_done, progress.bytes_total);
        assert_eq!(progress.error, None);
        let _ = fs::remove_dir_all(&out_dir);
    }
    let _ = fs::remove_dir_all(&root);
}

fn read_stored_zip(bytes: &[u8]) -> BTreeMap<String, (Vec<u8>, u32)> {
    let eocd = (0..=bytes.len().saturating_sub(4))
        .rev()
        .find(|&index| bytes[index..index + 4] == [0x50, 0x4b, 0x05, 0x06])
        .expect("ZIP EOCD");
    let count = u16::from_le_bytes([bytes[eocd + 10], bytes[eocd + 11]]) as usize;
    let central_offset =
        u32::from_le_bytes(bytes[eocd + 16..eocd + 20].try_into().unwrap()) as usize;
    let mut position = central_offset;
    let mut entries = BTreeMap::new();
    for _ in 0..count {
        assert_eq!(&bytes[position..position + 4], &[0x50, 0x4b, 0x01, 0x02]);
        let flags = u16::from_le_bytes([bytes[position + 8], bytes[position + 9]]);
        assert_ne!(flags & 0x0800, 0, "UTF-8 name flag");
        let crc = u32::from_le_bytes(bytes[position + 16..position + 20].try_into().unwrap());
        let size =
            u32::from_le_bytes(bytes[position + 24..position + 28].try_into().unwrap()) as usize;
        let name_len = u16::from_le_bytes([bytes[position + 28], bytes[position + 29]]) as usize;
        let extra_len = u16::from_le_bytes([bytes[position + 30], bytes[position + 31]]) as usize;
        let comment_len = u16::from_le_bytes([bytes[position + 32], bytes[position + 33]]) as usize;
        let local_offset =
            u32::from_le_bytes(bytes[position + 42..position + 46].try_into().unwrap()) as usize;
        let name =
            String::from_utf8(bytes[position + 46..position + 46 + name_len].to_vec()).unwrap();
        assert_eq!(
            &bytes[local_offset..local_offset + 4],
            &[0x50, 0x4b, 0x03, 0x04]
        );
        let local_name_len =
            u16::from_le_bytes([bytes[local_offset + 26], bytes[local_offset + 27]]) as usize;
        let local_extra_len =
            u16::from_le_bytes([bytes[local_offset + 28], bytes[local_offset + 29]]) as usize;
        let data_start = local_offset + 30 + local_name_len + local_extra_len;
        entries.insert(name, (bytes[data_start..data_start + size].to_vec(), crc));
        position += 46 + name_len + extra_len + comment_len;
    }
    entries
}

#[derive(Clone)]
struct ZipFixtureEntry {
    name: String,
    data: Vec<u8>,
    method: u16,
    flags: u16,
    external_attrs: u32,
    crc: Option<u32>,
    compressed_size: Option<u32>,
    uncompressed_size: Option<u32>,
}

impl ZipFixtureEntry {
    fn file(name: &str, data: &[u8]) -> Self {
        Self {
            name: name.to_string(),
            data: data.to_vec(),
            method: 0,
            flags: 0x0800,
            external_attrs: 0o100644u32 << 16,
            crc: None,
            compressed_size: None,
            uncompressed_size: None,
        }
    }

    fn deflated(name: &str, data: &[u8]) -> Self {
        Self {
            method: 8,
            ..Self::file(name, data)
        }
    }

    fn directory(name: &str) -> Self {
        let name = if name.ends_with('/') {
            name.to_string()
        } else {
            format!("{name}/")
        };
        Self {
            name,
            data: Vec::new(),
            method: 0,
            flags: 0x0800,
            external_attrs: (0o040755u32 << 16) | 0x10,
            crc: None,
            compressed_size: None,
            uncompressed_size: None,
        }
    }
}

fn build_fixture_zip(entries: &[ZipFixtureEntry]) -> Vec<u8> {
    use std::io::Write as _;
    let mut output = Vec::new();
    let mut central = Vec::new();
    for entry in entries {
        let local_offset = output.len() as u32;
        let name = entry.name.as_bytes();
        let payload = if entry.method == 8 {
            let mut encoder =
                flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
            encoder.write_all(&entry.data).unwrap();
            encoder.finish().unwrap()
        } else {
            entry.data.clone()
        };
        let crc = entry.crc.unwrap_or_else(|| crc32_update(0, &entry.data));
        let compressed = entry.compressed_size.unwrap_or(payload.len() as u32);
        let uncompressed = entry.uncompressed_size.unwrap_or(entry.data.len() as u32);
        push_le32(&mut output, 0x0403_4b50);
        push_le16(&mut output, 20);
        push_le16(&mut output, entry.flags);
        push_le16(&mut output, entry.method);
        push_le16(&mut output, 0);
        push_le16(&mut output, 0);
        push_le32(&mut output, crc);
        push_le32(&mut output, compressed);
        push_le32(&mut output, uncompressed);
        push_le16(&mut output, name.len() as u16);
        push_le16(&mut output, 0);
        output.extend_from_slice(name);
        output.extend_from_slice(&payload);

        push_le32(&mut central, 0x0201_4b50);
        push_le16(&mut central, 20);
        push_le16(&mut central, 20);
        push_le16(&mut central, entry.flags);
        push_le16(&mut central, entry.method);
        push_le16(&mut central, 0);
        push_le16(&mut central, 0);
        push_le32(&mut central, crc);
        push_le32(&mut central, compressed);
        push_le32(&mut central, uncompressed);
        push_le16(&mut central, name.len() as u16);
        push_le16(&mut central, 0);
        push_le16(&mut central, 0);
        push_le16(&mut central, 0);
        push_le16(&mut central, 0);
        push_le32(&mut central, entry.external_attrs);
        push_le32(&mut central, local_offset);
        central.extend_from_slice(name);
    }
    let central_offset = output.len() as u32;
    let central_size = central.len() as u32;
    output.extend_from_slice(&central);
    push_le32(&mut output, 0x0605_4b50);
    push_le16(&mut output, 0);
    push_le16(&mut output, 0);
    push_le16(&mut output, entries.len() as u16);
    push_le16(&mut output, entries.len() as u16);
    push_le32(&mut output, central_size);
    push_le32(&mut output, central_offset);
    push_le16(&mut output, 0);
    output
}

#[test]
fn archive_open_extracts_and_detects_vault_roots() {
    use super::zip_archive::{ArchiveLayout, PreparedVault};

    let root = temp_vault("zip-roots");
    let root_archive = root.join("root-vault.zip");
    fs::write(
        &root_archive,
        build_fixture_zip(&[
            ZipFixtureEntry::directory(".obsidian/"),
            ZipFixtureEntry::file(".obsidian/app.json", b"{}"),
            ZipFixtureEntry::deflated("Home.md", b"# Archive Home\n\n[[Note]]\n"),
            ZipFixtureEntry::deflated("Folder/Note.md", b"# Note from deflate\n\nContent.\n"),
        ]),
    )
    .unwrap();
    let prepared = PreparedVault::open(&root_archive).unwrap();
    let info = prepared.archive.as_ref().unwrap();
    assert_eq!(info.layout, ArchiveLayout::Root);
    assert!(info.is_obsidian_vault);
    assert!(prepared.is_archive());
    assert_eq!(
        prepared.root.file_name().and_then(|name| name.to_str()),
        Some("root-vault")
    );
    assert_eq!(
        fs::read_to_string(prepared.root.join("Home.md")).unwrap(),
        "# Archive Home\n\n[[Note]]\n"
    );
    assert_eq!(
        fs::read_to_string(prepared.root.join("Folder/Note.md")).unwrap(),
        "# Note from deflate\n\nContent.\n"
    );
    assert!(prepared.root.join(".obsidian/app.json").is_file());
    assert_eq!(
        validate_index_arg(&prepared.root, "Home.md").unwrap(),
        PathBuf::from("Home.md")
    );
    let extract_parent = info.extract_parent.clone();
    drop(prepared);
    assert!(!extract_parent.exists());
    assert!(root_archive.exists());

    let wrapper_archive = root.join("wrapped-vault.zip");
    fs::write(
        &wrapper_archive,
        build_fixture_zip(&[
            ZipFixtureEntry::directory("MyVault/"),
            ZipFixtureEntry::file("MyVault/.obsidian/app.json", b"{}"),
            ZipFixtureEntry::deflated("MyVault/Home.md", b"# Wrapper home\n"),
            ZipFixtureEntry::file("__MACOSX/._MyVault", b"metadata"),
        ]),
    )
    .unwrap();
    let prepared = PreparedVault::open(&wrapper_archive).unwrap();
    let info = prepared.archive.as_ref().unwrap();
    assert_eq!(info.layout, ArchiveLayout::SingleFolder("MyVault".into()));
    assert!(info.is_obsidian_vault);
    assert_eq!(
        prepared.root.file_name().and_then(|name| name.to_str()),
        Some("MyVault")
    );
    assert_eq!(
        validate_index_arg(&prepared.root, "Home.md").unwrap(),
        PathBuf::from("Home.md")
    );
    assert!(validate_index_arg(&prepared.root, "MyVault/Home.md").is_err());
    drop(prepared);

    let mixed_archive = root.join("mixed-vault.zip");
    fs::write(
        &mixed_archive,
        build_fixture_zip(&[
            ZipFixtureEntry::file("MyVault/.obsidian/app.json", b"{}"),
            ZipFixtureEntry::file("MyVault/Home.md", b"# Not the root\n"),
            ZipFixtureEntry::file("README.md", b"root readme"),
        ]),
    )
    .unwrap();
    let prepared = PreparedVault::open(&mixed_archive).unwrap();
    let info = prepared.archive.as_ref().unwrap();
    assert_eq!(info.layout, ArchiveLayout::Plain);
    assert!(!info.is_obsidian_vault);
    assert_eq!(prepared.root, info.extract_root);
    assert!(prepared.root.join("MyVault/.obsidian/app.json").is_file());
    assert!(validate_index_arg(&prepared.root, "MyVault/Home.md").is_ok());
    drop(prepared);

    let plain_archive = root.join("plain-vault.zip");
    fs::write(
        &plain_archive,
        build_fixture_zip(&[ZipFixtureEntry::file("Plain.md", b"# Plain\n")]),
    )
    .unwrap();
    let prepared = PreparedVault::open(&plain_archive).unwrap();
    assert_eq!(
        prepared.archive.as_ref().unwrap().layout,
        ArchiveLayout::Plain
    );
    assert!(!prepared.is_obsidian_vault());
    assert!(prepared.root.join("Plain.md").is_file());
    drop(prepared);

    let source = temp_vault("zip-writer-source");
    create_file(&source, "Note.md", b"# Written by VaultLite\n");
    create_file(&source, ".obsidian/app.json", b"{}");
    let out_dir = temp_vault("zip-writer-out");
    let output = out_dir.join("written-vault.zip");
    let filter = ArchiveFilter::from_request("whole", "", "").unwrap();
    let job = Arc::new(Mutex::new(ArchiveJob {
        filename: "written-vault.zip".into(),
        path: output.clone(),
        stage: "scanning".into(),
        files_done: 0,
        files_total: 0,
        bytes_done: 0,
        bytes_total: 0,
        archive_bytes: 0,
        error: None,
        created: SystemTime::now(),
        cancel_requested: false,
    }));
    build_archive(&source, &filter, &output, &job).unwrap();
    let prepared = PreparedVault::open(&output).unwrap();
    assert_eq!(
        prepared.archive.as_ref().unwrap().layout,
        ArchiveLayout::Root
    );
    assert_eq!(
        fs::read_to_string(prepared.root.join("Note.md")).unwrap(),
        "# Written by VaultLite\n"
    );
    drop(prepared);
    let _ = fs::remove_dir_all(&source);
    let _ = fs::remove_dir_all(&out_dir);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn archive_open_rejects_unsafe_entries_and_limits() {
    use super::zip_archive::PreparedVault;

    let root = temp_vault("zip-unsafe");
    let cases: Vec<(&str, Vec<ZipFixtureEntry>)> = vec![
        (
            "parent traversal",
            vec![ZipFixtureEntry::file("../escape.txt", b"x")],
        ),
        (
            "nested traversal",
            vec![ZipFixtureEntry::file("folder/../../escape.txt", b"x")],
        ),
        (
            "absolute path",
            vec![ZipFixtureEntry::file("/tmp/escape.txt", b"x")],
        ),
        (
            "backslash traversal",
            vec![ZipFixtureEntry::file("folder\\..\\escape.txt", b"x")],
        ),
        (
            "windows drive path",
            vec![ZipFixtureEntry::file("C:\\escape.txt", b"x")],
        ),
        (
            "symlink entry",
            vec![ZipFixtureEntry {
                external_attrs: 0o120777u32 << 16,
                ..ZipFixtureEntry::file("link", b"target")
            }],
        ),
        (
            "duplicate entry",
            vec![
                ZipFixtureEntry::file("Note.md", b"one"),
                ZipFixtureEntry::file("note.md", b"two"),
            ],
        ),
        (
            "encrypted entry",
            vec![ZipFixtureEntry {
                flags: 0x0801,
                ..ZipFixtureEntry::file("Secret.md", b"secret")
            }],
        ),
        (
            "unsupported compression",
            vec![ZipFixtureEntry {
                method: 99,
                ..ZipFixtureEntry::file("Note.md", b"data")
            }],
        ),
        (
            "file/folder conflict",
            vec![
                ZipFixtureEntry::file("Folder", b"file"),
                ZipFixtureEntry::file("Folder/Note.md", b"nested"),
            ],
        ),
        (
            "directory with data",
            vec![ZipFixtureEntry {
                data: b"unexpected".to_vec(),
                ..ZipFixtureEntry::directory("Folder/")
            }],
        ),
    ];
    for (index, (label, entries)) in cases.into_iter().enumerate() {
        let archive = root.join(format!("bad-{index}.zip"));
        fs::write(&archive, build_fixture_zip(&entries)).unwrap();
        match PreparedVault::open(&archive) {
            Ok(_) => panic!("{label} should be rejected"),
            Err(error) => assert!(!error.is_empty(), "{label} needs a message"),
        }
    }

    let limit_archive = root.join("too-large.zip");
    let mut oversized = Vec::new();
    for index in 0..5 {
        let mut entry = ZipFixtureEntry::file(&format!("big{index}.md"), b"x");
        entry.uncompressed_size = Some(1_000_000_000);
        oversized.push(entry);
    }
    fs::write(&limit_archive, build_fixture_zip(&oversized)).unwrap();
    let Err(error) = PreparedVault::open(&limit_archive) else {
        panic!("archive over the size limit should be rejected");
    };
    assert!(error.contains("extraction limit"), "{error}");

    let crc_archive = root.join("bad-crc.zip");
    fs::write(
        &crc_archive,
        build_fixture_zip(&[ZipFixtureEntry {
            crc: Some(0x1234_5678),
            ..ZipFixtureEntry::file("Note.md", b"hello")
        }]),
    )
    .unwrap();
    let Err(error) = PreparedVault::open(&crc_archive) else {
        panic!("archive with a bad CRC should be rejected");
    };
    assert!(error.contains("CRC mismatch"), "{error}");

    let bomb_archive = root.join("declared-too-small.zip");
    fs::write(
        &bomb_archive,
        build_fixture_zip(&[ZipFixtureEntry {
            uncompressed_size: Some(16),
            ..ZipFixtureEntry::deflated("Bomb.md", &[b'A'; 4096])
        }]),
    )
    .unwrap();
    let Err(error) = PreparedVault::open(&bomb_archive) else {
        panic!("archive expanding beyond its declared size should be rejected");
    };
    assert!(error.contains("expands beyond"), "{error}");

    let invalid_archive = root.join("invalid.zip");
    fs::write(&invalid_archive, b"not a zip archive").unwrap();
    let Err(error) = PreparedVault::open(&invalid_archive) else {
        panic!("non-ZIP file should be rejected");
    };
    assert!(error.contains("not a valid ZIP archive"), "{error}");

    let mut truncated = build_fixture_zip(&[ZipFixtureEntry::file("Note.md", b"hello")]);
    truncated.truncate(truncated.len() - 8);
    let truncated_archive = root.join("truncated.zip");
    fs::write(&truncated_archive, truncated).unwrap();
    assert!(PreparedVault::open(&truncated_archive).is_err());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn archive_open_reads_zip64_archives() {
    use super::zip_archive::{ArchiveLayout, PreparedVault};

    let root = temp_vault("zip64");
    let name = b"Note.md";
    let data = b"# Zip64 note\n";
    let crc = crc32_update(0, data);
    let mut bytes = Vec::new();
    let local_offset = 0u64;
    push_le32(&mut bytes, 0x0403_4b50);
    push_le16(&mut bytes, 45);
    push_le16(&mut bytes, 0x0800);
    push_le16(&mut bytes, 0);
    push_le16(&mut bytes, 0);
    push_le16(&mut bytes, 0);
    push_le32(&mut bytes, crc);
    push_le32(&mut bytes, data.len() as u32);
    push_le32(&mut bytes, data.len() as u32);
    push_le16(&mut bytes, name.len() as u16);
    push_le16(&mut bytes, 0);
    bytes.extend_from_slice(name);
    bytes.extend_from_slice(data);
    let central_offset = bytes.len() as u64;
    push_le32(&mut bytes, 0x0201_4b50);
    push_le16(&mut bytes, 45);
    push_le16(&mut bytes, 45);
    push_le16(&mut bytes, 0x0800);
    push_le16(&mut bytes, 0);
    push_le16(&mut bytes, 0);
    push_le16(&mut bytes, 0);
    push_le32(&mut bytes, crc);
    push_le32(&mut bytes, u32::MAX);
    push_le32(&mut bytes, u32::MAX);
    push_le16(&mut bytes, name.len() as u16);
    push_le16(&mut bytes, 32);
    push_le16(&mut bytes, 0);
    push_le16(&mut bytes, 0);
    push_le16(&mut bytes, 0xFFFF);
    push_le32(&mut bytes, 0o100644u32 << 16);
    push_le32(&mut bytes, u32::MAX);
    bytes.extend_from_slice(name);
    push_le16(&mut bytes, 0x0001);
    push_le16(&mut bytes, 28);
    bytes.extend_from_slice(&(data.len() as u64).to_le_bytes());
    bytes.extend_from_slice(&(data.len() as u64).to_le_bytes());
    bytes.extend_from_slice(&local_offset.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    let central_size = bytes.len() as u64 - central_offset;
    let zip64_offset = bytes.len() as u64;
    push_le32(&mut bytes, 0x0606_4b50);
    bytes.extend_from_slice(&44u64.to_le_bytes());
    push_le16(&mut bytes, 45);
    push_le16(&mut bytes, 45);
    push_le32(&mut bytes, 0);
    push_le32(&mut bytes, 0);
    bytes.extend_from_slice(&1u64.to_le_bytes());
    bytes.extend_from_slice(&1u64.to_le_bytes());
    bytes.extend_from_slice(&central_size.to_le_bytes());
    bytes.extend_from_slice(&central_offset.to_le_bytes());
    push_le32(&mut bytes, 0x0706_4b50);
    push_le32(&mut bytes, 0);
    bytes.extend_from_slice(&zip64_offset.to_le_bytes());
    push_le32(&mut bytes, 1);
    push_le32(&mut bytes, 0x0605_4b50);
    push_le16(&mut bytes, 0);
    push_le16(&mut bytes, 0);
    push_le16(&mut bytes, 0xFFFF);
    push_le16(&mut bytes, 0xFFFF);
    push_le32(&mut bytes, u32::MAX);
    push_le32(&mut bytes, u32::MAX);
    push_le16(&mut bytes, 0);
    let archive = root.join("zip64-vault.zip");
    fs::write(&archive, bytes).unwrap();
    let prepared = PreparedVault::open(&archive).unwrap();
    assert_eq!(
        prepared.archive.as_ref().unwrap().layout,
        ArchiveLayout::Plain
    );
    assert_eq!(
        fs::read_to_string(prepared.root.join("Note.md")).unwrap(),
        "# Zip64 note\n"
    );
    drop(prepared);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn property_preferences_ports_backups_and_atomic_writes() {
    let root = temp_vault("prop-prefs");
    let mut vaults = Vec::new();
    for index in 0..10 {
        let path = root.join(format!("Vault {index}"));
        fs::create_dir_all(&path).unwrap();
        vaults.push(path.canonicalize().unwrap());
    }
    let mut preferences = LauncherPreferences::default();
    for path in vaults.iter().take(10) {
        preferences.recent_vaults.retain(|value| value != path);
        preferences.recent_vaults.insert(0, path.clone());
        preferences.recent_vaults.truncate(8);
    }
    preferences.last_vault = preferences.recent_vaults.first().cloned();
    preferences.last_homepage = "Home page.md".into();
    for index in 0..10 {
        let page = format!("Page {index} ü.md");
        preferences.recent_homepages.retain(|value| value != &page);
        preferences.recent_homepages.insert(0, page);
        preferences.recent_homepages.truncate(8);
    }
    assert!(preferences.recent_vaults.len() <= 8);
    assert!(preferences.recent_homepages.len() <= 8);
    let rendered = preferences.render();
    assert!(!rendered.contains('\r'));
    assert!(rendered.contains('\n'));
    let parsed = LauncherPreferences::from_text(&rendered);
    assert_eq!(parsed.last_vault, preferences.last_vault);
    assert_eq!(parsed.last_homepage, preferences.last_homepage);
    assert_eq!(parsed.recent_vaults, preferences.recent_vaults);
    assert_eq!(parsed.recent_homepages.len(), 8);
    assert_eq!(parsed.recent_homepages[0], preferences.last_homepage);
    assert_eq!(
        parsed.render(),
        LauncherPreferences::from_text(&parsed.render()).render()
    );

    let invalid = LauncherPreferences::from_text(&format!(
        "vault={}\nrecent_vault={}\nhomepage=Home.md\nrecent_homepage=Home.md\nrecent_homepage=\n",
        root.join("missing").display(),
        root.join("also-missing").display()
    ));
    assert_eq!(invalid.last_vault, None);
    assert!(invalid.recent_vaults.is_empty());
    assert_eq!(invalid.last_homepage, "Home.md");
    assert_eq!(invalid.recent_homepages, vec!["Home.md".to_string()]);
    assert!(is_valid_vault(&vaults[0]));
    assert!(!is_valid_vault(&root.join("missing")));
    let archive_path = root.join("vault.zip");
    fs::write(&archive_path, b"zip").unwrap();
    assert!(is_valid_vault(&archive_path));
    let not_archive = root.join("note.txt");
    fs::write(&not_archive, b"text").unwrap();
    assert!(!is_valid_vault(&not_archive));
    assert!(!is_obsidian_vault(&vaults[0]));
    fs::create_dir_all(vaults[0].join(".obsidian")).unwrap();
    assert!(is_obsidian_vault(&vaults[0]));
    let _ = fs::remove_dir_all(&root);

    let mut rng = Rng::new(0x9017_55AA);
    for _ in 0..256 {
        let port = rng.below(65536);
        assert_eq!(parse_port(&port.to_string()).unwrap(), port as u16);
        assert_eq!(parse_port(&format!("  {port}  ")).unwrap(), port as u16);
    }
    assert_eq!(parse_port("").unwrap(), 0);
    assert_eq!(parse_port("   ").unwrap(), 0);
    for invalid in ["-1", "65536", "http", "1.5", "1 2"] {
        assert!(parse_port(invalid).is_err(), "{invalid}");
    }

    let backup_root = temp_vault("prop-backups-root");
    let backup_dir = temp_vault("prop-backups-dir");
    let note = backup_root.join("Folder/Note.md");
    for index in 0..60 {
        backup_note_to(
            &backup_dir,
            &backup_root,
            &note,
            format!("backup content {index}").as_bytes(),
        );
    }
    let mut backups: Vec<PathBuf> = fs::read_dir(&backup_dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    backups.sort();
    assert_eq!(backups.len(), 50);
    assert!(backups
        .iter()
        .all(|path| path.extension().and_then(|value| value.to_str()) == Some("md")));
    assert!(backups.iter().any(|path| {
        fs::read_to_string(path)
            .map(|content| content == "backup content 59")
            .unwrap_or(false)
    }));
    let _ = fs::remove_dir_all(&backup_root);
    let _ = fs::remove_dir_all(&backup_dir);

    let atomic_root = temp_vault("prop-atomic");
    let atomic_note = atomic_root.join("Note.md");
    fs::write(&atomic_note, "old").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&atomic_note, fs::Permissions::from_mode(0o640)).unwrap();
        let content = format!("new content é中😀\n{}", "line\n".repeat(1000));
        write_note_atomic(&atomic_note, &content).unwrap();
        assert_eq!(fs::read_to_string(&atomic_note).unwrap(), content);
        let mode = fs::metadata(&atomic_note).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o640);
    }
    assert!(fs::read_dir(&atomic_root).unwrap().flatten().all(|entry| {
        !entry
            .file_name()
            .to_string_lossy()
            .contains(".vaultlite-tmp-")
    }));
    let _ = fs::remove_dir_all(&atomic_root);
}

fn http_request_for_property(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> (u16, HashMap<String, String>, String) {
    use std::net::TcpStream;
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let mut request =
        format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n");
    for (name, value) in headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    if !body.is_empty() || method == "POST" || method == "PUT" {
        request.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    request.push_str("\r\n");
    request.push_str(body);
    stream.write_all(request.as_bytes()).unwrap();
    let mut response_bytes = Vec::new();
    stream.read_to_end(&mut response_bytes).unwrap();
    let response = String::from_utf8_lossy(&response_bytes);
    let (head, response_body) = response.split_once("\r\n\r\n").unwrap_or((&response, ""));
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|value| value.parse::<u16>().ok())
        .unwrap_or(0);
    let mut parsed_headers = HashMap::new();
    for line in head.lines().skip(1) {
        if let Some((name, value)) = line.split_once(':') {
            parsed_headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    (status, parsed_headers, response_body.to_string())
}

#[test]
fn property_api_routes_reject_non_post_and_missing_tokens() {
    let root = temp_vault("prop-api");
    create_file(&root, "Note.md", b"# Note\n\nbody\n");
    let server = start_server_for_vault(&root, None, false, 0).unwrap();
    let port: u16 = server
        .url
        .trim_start_matches("http://127.0.0.1:")
        .trim_end_matches('/')
        .parse()
        .unwrap();
    for _ in 0..300 {
        let (status, _, body) = http_request_for_property(port, "GET", "/revision", &[], "");
        if status == 200 && body.contains("\"ready\":true") {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    let routes = [
        "/api/quit",
        "/api/open-config-folder",
        "/api/note/Note%2Emd",
        "/api/archive",
        "/api/archive/status",
        "/api/archive/download",
        "/api/archive/cancel",
        "/api/commands",
        "/api/startup-qr",
        "/api/files/create",
        "/api/files/rename",
        "/api/files/move",
        "/api/files/delete",
    ];
    for route in routes {
        let (status, _, _) = http_request_for_property(port, "GET", route, &[], "");
        assert_eq!(status, 405, "GET {route}");
        let (status, _, _) = http_request_for_property(port, "PUT", route, &[], "");
        assert_eq!(status, 405, "PUT {route}");
        let (status, _, _) = http_request_for_property(port, "POST", route, &[], "");
        assert_eq!(status, 403, "unauthenticated POST {route}");
        let (status, _, _) = http_request_for_property(
            port,
            "POST",
            route,
            &[("X-VaultLite-Token", "wrong-token")],
            "",
        );
        assert_eq!(status, 403, "wrong token POST {route}");
    }
    drop(server);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn property_markdown_code_masking_headings_and_fragments_hold() {
    let root = temp_vault("prop-code-links");
    create_file(&root, "B.md", b"# B\n");
    create_file(&root, "Target.md", b"# Target\n\n## Part One\n\nBody.\n");
    create_file(&root, "img.png", b"png");
    create_file(&root, "doc.pdf", b"%PDF");
    let source = "`[[B]]` and `[x](B.md)`\n\n```md\n[[B]]\n![[B.md]]\n[x](B.md)\n```\n\n[[B]] and [[#Q&A]]\n\n[Part](Target.md#Part%20One)\n\n![doc](doc.pdf)\n";
    let index = VaultIndex::build(&root);
    let html = render_note(&root, &index, Path::new("A.md"), "A", source);
    assert!(html.contains("`[[B]]`") || html.contains("[[B]]"));
    assert!(!html.contains("VLXEMBED"));
    assert!(html.contains("[[B]]"));
    assert!(html.contains("href=\"/note/B%2Emd\""));
    assert!(html.contains("href=\"/note/Target%2Emd#part-one\""));
    assert!(!html.contains("src=\"/asset/doc%2Epdf\""));
    assert!(html.contains("href=\"/file/doc%2Epdf\""));
    let code_only = parse_note(
        &root,
        &root.join("CodeOnly.md"),
        FileStamp {
            len: 0,
            modified: None,
        },
        "`[[B]]`\n\n```\n[x](B.md)\n```\n",
    );
    assert!(code_only.links.is_empty());

    let headings = "# Q&A\n\n[[#Q&A]]\n\n# A\n\n# A-2\n\n# A\n";
    create_file(&root, "Heads.md", headings.as_bytes());
    let rendered = render_note(&root, &index, Path::new("Heads.md"), "Heads", headings);
    assert!(rendered.contains("id=\"q-a\""));
    assert!(rendered.contains("href=\"#q-a\""));
    assert!(rendered.contains("Q&amp;A"));
    assert!(!rendered.contains("Q&amp;amp;A"));
    let mut ids = Vec::new();
    for piece in rendered.split("<h").skip(1) {
        if let Some((_, rest)) = piece.split_once(" id=\"") {
            if let Some((id, _)) = rest.split_once('"') {
                ids.push(id.to_string());
            }
        }
    }
    let unique: HashSet<_> = ids.iter().collect();
    assert_eq!(ids.len(), unique.len(), "duplicate heading ids: {ids:?}");

    assert_eq!(markdown_destination("<My Note.md> \"Title\""), "My Note.md");
    assert_eq!(
        local_vault_route("http://localhost:8080/note/Target.md#Heading"),
        Some(("note".to_string(), "Target.md#Heading".to_string()))
    );
    assert!(local_vault_route("http://localhost:80@evil.com/note/Target.md").is_none());
    assert!(heading_anchor("^x\" onmouseover=\"alert(1)")
        .find('"')
        .is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn property_markdown_extension_links_and_frontmatter_hold() {
    let root = temp_vault("prop-markdown-extension");
    create_file(&root, "Note.markdown", b"# Note\n\nneedle\n");
    create_file(&root, "B.md", b"# B\n");
    create_file(&root, "A.md", b"[B](B)\n\n![audio](song.mp3)\n");
    create_file(&root, "song.mp3", b"audio");
    create_file(
        &root,
        "Meta.md",
        b"---\nauthor:\n  name: Alice\n- area: work\ntitle: Real\n---\nBody\n",
    );
    assert!(is_markdown(Path::new("Note.markdown")));
    assert_eq!(
        content_type(Path::new("Note.markdown")),
        "text/markdown; charset=utf-8"
    );
    let index = VaultIndex::build(&root);
    assert_eq!(
        resolve_markdown_target(&root, Path::new("A.md"), "Note", &index),
        Some(root.join("Note.markdown").canonicalize().unwrap())
    );
    let state = ready_state(&root);
    let snapshot = state.snapshot();
    assert!(search_snapshot_json(&root, &snapshot, "needle").contains("Note.markdown"));
    let (by_target, by_source) = build_backlink_index(&root, &index);
    let b = index_of_path(&root, &index, &root.join("B.md")).unwrap();
    let a = index_of_path(&root, &index, &root.join("A.md")).unwrap();
    assert_eq!(by_target.get(&b), Some(&vec![a]));
    assert!(by_source
        .get(&a)
        .is_some_and(|targets| targets.contains(&b)));
    let rendered = render_note(
        &root,
        &index,
        Path::new("A.md"),
        "A",
        "[B](B)\n\n![audio](song.mp3)\n",
    );
    assert!(rendered.contains("href=\"/note/B%2Emd\""));
    assert!(rendered.contains("href=\"/file/song%2Emp3\""));
    let properties = frontmatter_properties(&root.join("Meta.md"));
    assert!(properties
        .iter()
        .any(|(key, value)| key == "title" && value == "Real"));
    assert!(!properties
        .iter()
        .any(|(key, _)| key == "name" || key == "area"));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn property_callouts_ignore_code_and_bound_recursion() {
    let code = "```md\n> [!note]\n> body\n```\n\n> [!tip]\n> real\n";
    let html = render_markdown_fragment(code);
    assert!(html.contains("&gt; [!note]"));
    assert!(html.contains("class=\"callout callout-tip\""));
    assert_eq!(html.matches("class=\"callout ").count(), 1);

    let mut nested = String::new();
    for depth in 1..=80 {
        nested.push_str(&format!("{} [!note] Level {depth}\n", ">".repeat(depth)));
    }
    let rendered = render_markdown_fragment(&nested);
    assert!(!rendered.is_empty());
    assert!(rendered.len() < 200_000);
    let _ = render_markdown_fragment("> [!note]\n> ```\n> a\n>\n> b\n> ```\n");
}

#[test]
fn property_snippets_host_validation_and_archive_cancel_are_safe() {
    let body = format!("{}needle", "İ".repeat(49));
    let lower = body.to_lowercase();
    let position = lower.find("needle").unwrap();
    let snippet = snippet_around(&body, Some(position));
    assert!(snippet.contains("needle"), "snippet: {snippet:?}");

    for valid in [
        "127.0.0.1:8080",
        "localhost:3000",
        "localhost",
        "[::1]:80",
        "192.168.1.25:8080",
    ] {
        assert!(valid_host_authority(valid), "rejected host {valid}");
    }
    for invalid in [
        "evil.example:8080",
        "localhost:80@evil.com",
        "127.0.0.1:0",
        "localhost:abc",
        "",
    ] {
        assert!(!valid_host_authority(invalid), "accepted host {invalid}");
    }

    let root = temp_vault("prop-archive-perms");
    let out_dir = temp_vault("prop-archive-perms-out");
    let output = out_dir.join("out.zip");
    let filter = ArchiveFilter::from_request("notes", "", "").unwrap();
    let job = Arc::new(Mutex::new(ArchiveJob {
        filename: "out.zip".into(),
        path: output.clone(),
        stage: "scanning".into(),
        files_done: 0,
        files_total: 0,
        bytes_done: 0,
        bytes_total: 0,
        archive_bytes: 0,
        error: None,
        created: SystemTime::now(),
        cancel_requested: true,
    }));
    assert!(build_archive(&root, &filter, &output, &job).is_err());
    assert!(!output.exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let file = create_archive_output(&output).unwrap();
        drop(file);
        let mode = fs::metadata(&output).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&out_dir);
}

#[test]
fn property_http_host_origin_and_archive_get_routes() {
    let root = temp_vault("prop-host");
    create_file(&root, "Note.md", b"# Note\n");
    let server = start_server_for_vault(&root, None, false, 0).unwrap();
    let port: u16 = server
        .url
        .trim_start_matches("http://127.0.0.1:")
        .trim_end_matches('/')
        .parse()
        .unwrap();
    for _ in 0..300 {
        let (status, _, body) = http_request_for_property(port, "GET", "/revision", &[], "");
        if status == 200 && body.contains("\"ready\":true") {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    let raw_request = |request: &str| -> (u16, String) {
        use std::io::{Read, Write};
        use std::net::TcpStream;
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).unwrap();
        let response = String::from_utf8_lossy(&bytes).to_string();
        let status = response
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|value| value.parse().ok())
            .unwrap_or(0);
        (status, response)
    };
    let (status, _) = raw_request(&format!(
        "GET / HTTP/1.1\r\nHost: evil.example:{port}\r\nConnection: close\r\n\r\n"
    ));
    assert_eq!(status, 403);
    let (status, _) = raw_request(&format!(
        "POST /api/quit HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://evil.example\r\nX-VaultLite-Token: test-token\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    ));
    assert_eq!(status, 403);
    let (status, _, _) =
        http_request_for_property(port, "GET", "/archive-download/not-a-job", &[], "");
    assert_eq!(status, 404);
    drop(server);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn read_only_mode_blocks_vault_mutations_and_reports_config() {
    let root = temp_vault("read-only");
    create_file(&root, "Note.md", b"# Note\n\nOriginal body.\n");
    create_file(&root, ".obsidian/app.json", b"{}");
    let read_only_config = UiConfig::default().to_json_with_options("Test", "tok", true);
    assert!(read_only_config.contains("\"readOnly\":true"));
    let writable_config = UiConfig::default().to_json_with_options("Test", "tok", false);
    assert!(writable_config.contains("\"readOnly\":false"));

    let server = start_server_for_vault_with_options(&root, None, false, 0, true).unwrap();
    let port: u16 = server
        .url
        .trim_start_matches("http://127.0.0.1:")
        .trim_end_matches('/')
        .parse()
        .unwrap();
    for _ in 0..300 {
        let (status, _, body) = http_request_for_property(port, "GET", "/revision", &[], "");
        if status == 200 && body.contains("\"ready\":true") {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }

    let (status, _, body) = http_request_for_property(port, "GET", "/note/Note%2Emd", &[], "");
    assert_eq!(status, 200);
    assert!(body.contains("Original body."));
    assert!(body.contains("\"readOnly\":true"));

    let (status, _, body) = http_request_for_property(port, "GET", "/network-info", &[], "");
    assert_eq!(status, 200);
    assert!(body.contains("\"readOnly\":true"));
    assert!(body.contains("\"localUrl\":\"http://127.0.0.1:"));
    assert!(body.contains("\"lanUrl\":null"));

    let (status, _, body) = http_request_for_property(port, "GET", "/qr.svg", &[], "");
    assert_eq!(status, 404);
    assert!(body.contains("LAN access is not enabled"));
    let (status, _, body) =
        http_request_for_property(port, "GET", "/qr.svg?download=Note%2Emd", &[], "");
    assert_eq!(status, 404);
    assert!(body.contains("LAN access is not enabled"));
    let (status, _, body) = http_request_for_property(port, "GET", "/qr", &[], "");
    assert_eq!(status, 404);
    assert!(body.contains("LAN access is not enabled"));
    let (status, headers, body) = http_request_for_property(
        port,
        "POST",
        "/api/startup-qr",
        &[("X-VaultLite-Token", "test-token")],
        "",
    );
    assert_eq!(status, 200);
    assert_eq!(
        headers.get("content-type").map(String::as_str),
        Some("application/json; charset=utf-8")
    );
    assert_eq!(body, "{\"show\":false}");

    let (status, _, body) = http_request_for_property(
        port,
        "POST",
        "/api/note/Note%2Emd",
        &[
            ("X-VaultLite-Token", "test-token"),
            ("Content-Type", "text/plain"),
        ],
        "# Changed\n",
    );
    assert_eq!(status, 403);
    assert!(body.contains("Vault is read-only"));
    assert!(fs::read_to_string(root.join("Note.md"))
        .unwrap()
        .contains("Original body."));

    let (status, _, body) = http_request_for_property(
        port,
        "POST",
        "/api/files/create",
        &[
            ("X-VaultLite-Token", "test-token"),
            ("Content-Type", "application/json"),
        ],
        "{\"kind\":\"note\",\"name\":\"Blocked\"}",
    );
    assert_eq!(status, 403);
    assert!(body.contains("Vault is read-only"));
    assert!(!root.join("Blocked.md").exists());

    let (status, _, body) = http_request_for_property(
        port,
        "POST",
        "/api/files/delete",
        &[
            ("X-VaultLite-Token", "test-token"),
            ("Content-Type", "application/json"),
        ],
        "{\"path\":\"Note.md\"}",
    );
    assert_eq!(status, 403);
    assert!(body.contains("Vault is read-only"));
    assert!(root.join("Note.md").exists());

    drop(server);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn search_operators_tags_and_tasks_filter_correctly() {
    let root = temp_vault("search-ops");
    create_file(
        &root,
        "Alpha.md",
        br#"---
tags: [Project, Alpha]
---
# Alpha

Needle phrase Here.

- [ ] Todo item alpha
- [x] Done item beta
#inline-tag **#bold-tag** `#code-tag` [[Beta]]

```
#fenced-tag
- [ ] fenced todo
```
"#,
    );
    create_file(
        &root,
        "Folder/Beta.md",
        b"# Beta\n\nneedle phrase lower only\n\n- [x] Finished Alpha\n\n#project/sub\n",
    );
    create_file(&root, "Gamma.md", b"# Gamma\n\nCaseneedle body.\n");
    create_file(
        &root,
        "Tasks.md",
        b"# Tasks\n\n> - [ ] quoted task not parsed\n\n1. [ ] ordered todo gamma\n",
    );
    create_file(
        &root,
        "HtmlInMd.md",
        b"<p color=#fff>Styled #visible-tag</p>\n<span data-x=#abc></span>\n",
    );
    create_file(
        &root,
        "NotMarkdown.html",
        b"---\ntags: [html-only]\n---\n<p color=#def>#html-tag</p>\n",
    );
    create_file(
        &root,
        "Board.canvas",
        br##"{"nodes":[{"id":"1","type":"text","text":"#canvas-tag"}]}"##,
    );
    create_file(&root, "Plain.txt", b"#plain-tag\n");
    let state = ready_state(&root);
    let snapshot = state.snapshot();

    let alpha = snapshot
        .search
        .iter()
        .find(|entry| entry.path.as_ref() == "Alpha.md")
        .unwrap();
    assert!(alpha.tags.iter().any(|tag| tag == "project"));
    assert!(alpha.tags.iter().any(|tag| tag == "alpha"));
    assert!(alpha.tags.iter().any(|tag| tag == "inline-tag"));
    assert!(alpha.tags.iter().any(|tag| tag == "bold-tag"));
    assert!(!alpha.tags.iter().any(|tag| tag == "code-tag"));
    assert!(!alpha.tags.iter().any(|tag| tag == "fenced-tag"));
    assert_eq!(alpha.tasks.len(), 2);
    assert!(!alpha.tasks[0].done);
    assert!(alpha.tasks[1].done);
    let beta = snapshot
        .search
        .iter()
        .find(|entry| entry.path.as_ref() == "Folder/Beta.md")
        .unwrap();
    assert!(beta.tags.iter().any(|tag| tag == "project/sub"));
    assert_eq!(beta.tasks.len(), 1);
    let tasks_entry = snapshot
        .search
        .iter()
        .find(|entry| entry.path.as_ref() == "Tasks.md")
        .unwrap();
    assert_eq!(tasks_entry.tasks.len(), 1);
    assert!(tasks_entry.tasks[0]
        .text_lower
        .contains("ordered todo gamma"));
    assert!(snapshot
        .tags
        .iter()
        .any(|(tag, count)| tag == "project" && *count == 1));
    assert!(snapshot
        .tags
        .iter()
        .any(|(tag, count)| tag == "project/sub" && *count == 1));
    let html_entry = snapshot
        .search
        .iter()
        .find(|entry| entry.path.as_ref() == "HtmlInMd.md")
        .unwrap();
    assert!(html_entry.tags.iter().any(|tag| tag == "visible-tag"));
    for forbidden in [
        "fff",
        "abc",
        "html-only",
        "def",
        "html-tag",
        "canvas-tag",
        "plain-tag",
    ] {
        assert!(
            !snapshot.tags.iter().any(|(tag, _)| tag == forbidden),
            "non-Markdown/HTML markup tag leaked into index: {forbidden}"
        );
    }

    let paths = |query: &str| -> Vec<String> {
        let json = parse_json(&search_snapshot_json(&root, &snapshot, query));
        json.get("results")
            .and_then(|value| value.as_sequence())
            .map(|results| {
                results
                    .iter()
                    .filter_map(|item| {
                        item.get("path")
                            .and_then(|path| path.as_str())
                            .map(str::to_string)
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let contains = |list: &[String], path: &str| list.iter().any(|item| item == path);

    let results = paths("file:alpha");
    assert!(contains(&results, "Alpha.md"));
    assert!(!contains(&results, "Folder/Beta.md"));

    let results = paths("path:folder beta");
    assert_eq!(results, vec!["Folder/Beta.md"]);

    let results = paths("tag:#project");
    assert!(contains(&results, "Alpha.md"));
    assert!(contains(&results, "Folder/Beta.md"));
    assert!(!contains(&results, "Gamma.md"));

    let results = paths("tag:project/sub");
    assert_eq!(results, vec!["Folder/Beta.md"]);

    let results = paths("content:\"Needle phrase\"");
    assert!(contains(&results, "Alpha.md"));
    assert!(contains(&results, "Folder/Beta.md"));
    assert!(!contains(&results, "Gamma.md"));

    let results = paths("-tag:alpha");
    assert!(!contains(&results, "Alpha.md"));
    assert!(contains(&results, "Folder/Beta.md"));

    let results = paths("task:alpha");
    assert!(contains(&results, "Alpha.md"));
    assert!(contains(&results, "Folder/Beta.md"));
    assert!(!contains(&results, "Gamma.md"));

    let results = paths("task-todo:todo");
    assert!(contains(&results, "Alpha.md"));
    assert!(contains(&results, "Tasks.md"));
    assert!(!contains(&results, "Folder/Beta.md"));

    let results = paths("task-done:alpha");
    assert!(contains(&results, "Folder/Beta.md"));
    assert!(!contains(&results, "Alpha.md"));

    let results = paths("file:alpha OR file:gamma");
    assert!(contains(&results, "Alpha.md"));
    assert!(contains(&results, "Gamma.md"));
    assert!(!contains(&results, "Folder/Beta.md"));

    let results = paths("(file:alpha OR file:gamma) -tag:project");
    assert_eq!(results, vec!["Gamma.md"]);
    let results = paths("(file:alpha OR file:beta) -tag:project");
    assert!(results.is_empty());

    let results = paths("file:Al*");
    assert_eq!(results, vec!["Alpha.md"]);

    let results = paths("match-case:Needle");
    assert_eq!(results, vec!["Alpha.md"]);
    let json = parse_json(&search_snapshot_json(&root, &snapshot, "match-case:Needle"));
    let terms = json
        .get("terms")
        .and_then(|value| value.as_sequence())
        .unwrap();
    assert_eq!(terms.len(), 1);
    assert_eq!(terms[0].as_str(), Some("Needle"));

    let tag_json = parse_json(&tags_snapshot_json(&snapshot));
    let tags = tag_json
        .get("tags")
        .and_then(|value| value.as_sequence())
        .unwrap();
    assert!(tags.iter().any(|item| {
        item.get("tag").and_then(|tag| tag.as_str()) == Some("project")
            && item.get("count").and_then(|count| count.as_u64()) == Some(1)
    }));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn file_management_safety_and_trash_round_trip() {
    let root = temp_vault("files");
    create_file(&root, ".obsidian/app.json", b"{}");
    create_file(&root, "Folder/Inner.md", b"# Inner\n");
    create_file(&root, "Note.md", b"# Note\n");

    assert!(payload_relative("../escape").is_err());
    assert!(payload_relative("/absolute").is_err());
    assert!(payload_relative(".obsidian/app.json").is_err());
    assert!(payload_relative(".git/config").is_err());
    assert!(payload_relative("Folder/../Note.md").is_err());
    assert_eq!(
        payload_relative("./Folder/x.md").unwrap(),
        PathBuf::from("Folder/x.md")
    );
    assert!(payload_relative("").is_err());

    assert!(validate_entry_name(".hidden").is_err());
    assert!(validate_entry_name("../bad").is_err());
    assert!(validate_entry_name("a/b").is_err());
    assert!(validate_entry_name("bad:name").is_err());
    assert!(validate_entry_name("Good name-1").is_ok());

    let created = create_vault_entry(&root, "note", "Folder", "New", None).unwrap();
    assert_eq!(created, root.join("Folder/New.md"));
    assert!(fs::read_to_string(&created).unwrap().contains("# New"));
    assert!(create_vault_entry(&root, "note", "Folder", "New", None)
        .unwrap_err()
        .contains("already exists"));
    assert!(create_vault_entry(&root, "note", ".obsidian", "Blocked", None).is_err());
    assert!(create_vault_entry(&root, "note", "../outside", "Blocked", None).is_err());
    assert!(create_vault_entry(&root, "folder", "", ".hidden", None).is_err());
    let folder = create_vault_entry(&root, "folder", "", "Projects", None).unwrap();
    assert!(folder.is_dir());

    let renamed = rename_vault_entry(&root, "Folder/New.md", "Renamed").unwrap();
    assert_eq!(renamed, root.join("Folder/Renamed.md"));
    assert!(rename_vault_entry(&root, "Folder/Renamed.md", "../Bad").is_err());
    assert!(rename_vault_entry(&root, ".obsidian/app.json", "bad").is_err());
    assert!(rename_vault_entry(&root, "Folder/Renamed.md", "Renamed").is_ok());

    create_file(&root, "Folder/Taken.md", b"taken");
    assert!(rename_vault_entry(&root, "Folder/Renamed.md", "Taken")
        .unwrap_err()
        .contains("already exists"));

    let moved = move_vault_entry(&root, "Folder/Taken.md", "Projects").unwrap();
    assert_eq!(moved, root.join("Projects/Taken.md"));
    assert!(move_vault_entry(&root, "Projects/Taken.md", "Projects").is_ok());
    assert!(move_vault_entry(&root, "Projects", "Projects").is_err());
    assert!(move_vault_entry(&root, "Projects/Taken.md", ".obsidian").is_err());
    create_file(&root, "Projects/Taken.md", b"taken");
    assert!(move_vault_entry(&root, "Folder/Inner.md", ".obsidian").is_err());

    let trash = temp_vault("files-trash");
    let trashed = trash_vault_entry(&root, "Note.md", &trash).unwrap();
    assert!(!root.join("Note.md").exists());
    assert!(trashed.starts_with(&trash));
    assert_eq!(fs::read_to_string(&trashed).unwrap(), "# Note\n");
    let trashed_folder = trash_vault_entry(&root, "Folder", &trash).unwrap();
    assert!(!root.join("Folder").exists());
    assert_eq!(
        fs::read_to_string(trashed_folder.join("Inner.md")).unwrap(),
        "# Inner\n"
    );
    assert!(trash_vault_entry(&root, "Missing.md", &trash)
        .unwrap_err()
        .contains("not found"));
    assert!(trash_vault_entry(&root, ".obsidian", &trash).is_err());

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let outside = temp_vault("files-outside");
        create_file(&outside, "Secret.md", b"secret");
        symlink(outside.join("Secret.md"), root.join("Link.md")).unwrap();
        assert!(vault_existing_path(&root, "Link.md")
            .unwrap_err()
            .contains("Symlinks"));
        assert!(trash_vault_entry(&root, "Link.md", &trash).is_err());
        let _ = fs::remove_dir_all(&outside);
    }

    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&trash);
}

#[test]
fn file_management_api_create_rename_move_and_conflicts() {
    let root = temp_vault("files-api");
    create_file(&root, "Existing.md", b"# Existing\n");
    create_file(&root, "Other.md", b"# Other\n");
    let server = start_server_for_vault(&root, None, false, 0).unwrap();
    let port: u16 = server
        .url
        .trim_start_matches("http://127.0.0.1:")
        .trim_end_matches('/')
        .parse()
        .unwrap();
    for _ in 0..300 {
        let (status, _, body) = http_request_for_property(port, "GET", "/revision", &[], "");
        if status == 200 && body.contains("\"ready\":true") {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    let post = |route: &str, body: &str| {
        http_request_for_property(
            port,
            "POST",
            route,
            &[
                ("X-VaultLite-Token", "test-token"),
                ("Content-Type", "application/json"),
            ],
            body,
        )
    };

    let (status, _, body) = post(
        "/api/files/create",
        "{\"kind\":\"folder\",\"folder\":\"\",\"name\":\"Work\"}",
    );
    assert_eq!(status, 200, "create folder failed: {body}");
    assert!(root.join("Work").is_dir());

    let (status, _, body) = post(
        "/api/files/create",
        "{\"kind\":\"note\",\"folder\":\"Work\",\"name\":\"Plan\"}",
    );
    assert_eq!(status, 200, "create note failed: {body}");
    let created = parse_json(&body);
    assert_eq!(
        created.get("path").and_then(|value| value.as_str()),
        Some("Work/Plan.md")
    );
    assert!(root.join("Work/Plan.md").is_file());

    let (status, _, body) = post(
        "/api/files/create",
        "{\"kind\":\"note\",\"folder\":\"Work\",\"name\":\"Plan\"}",
    );
    assert_eq!(status, 409, "duplicate create should conflict: {body}");
    assert!(body.contains("already exists"));

    let (status, _, body) = post(
        "/api/files/rename",
        "{\"path\":\"Work/Plan.md\",\"name\":\"Roadmap\"}",
    );
    assert_eq!(status, 200, "rename failed: {body}");
    assert!(root.join("Work/Roadmap.md").is_file());
    assert!(!root.join("Work/Plan.md").exists());

    let (status, _, body) = post(
        "/api/files/rename",
        "{\"path\":\"Work/Roadmap.md\",\"name\":\"../Escape\"}",
    );
    assert_eq!(status, 400, "invalid rename should fail: {body}");

    let (status, _, body) = post(
        "/api/files/move",
        "{\"path\":\"Work/Roadmap.md\",\"folder\":\"\"}",
    );
    assert_eq!(status, 200, "move failed: {body}");
    assert!(root.join("Roadmap.md").is_file());
    assert!(!root.join("Work/Roadmap.md").exists());

    let (status, _, body) = post(
        "/api/files/move",
        "{\"path\":\"Roadmap.md\",\"folder\":\"Work\"}",
    );
    assert_eq!(status, 200, "move back failed: {body}");
    let (status, _, body) = post(
        "/api/files/move",
        "{\"path\":\"Existing.md\",\"folder\":\"Work\"}",
    );
    assert_eq!(status, 200, "move existing failed: {body}");

    let (status, _, body) = post(
        "/api/files/create",
        "{\"kind\":\"note\",\"folder\":\"Work\",\"name\":\"Existing\"}",
    );
    assert_eq!(status, 409, "collision create should conflict: {body}");

    let (status, _, body) = post(
        "/api/files/rename",
        "{\"path\":\"Work/Existing.md\",\"name\":\"Other\"}",
    );
    assert_eq!(
        status, 200,
        "rename into Work/Other.md should succeed: {body}"
    );
    let (status, _, body) = post(
        "/api/files/move",
        "{\"path\":\"Work/Other.md\",\"folder\":\".obsidian\"}",
    );
    assert_eq!(status, 400, "protected destination should fail: {body}");

    let (status, _, body) = post("/api/files/delete", "{\"path\":\".obsidian\"}");
    assert_eq!(status, 400, "deleting protected folder should fail: {body}");

    let (status, _, body) = http_request_for_property(
        port,
        "POST",
        "/api/files/create",
        &[("Content-Type", "application/json")],
        "{\"name\":\"NoToken\"}",
    );
    assert_eq!(status, 403, "missing token should fail: {body}");

    drop(server);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn bases_filters_formulas_views_sorting_and_escaping() {
    let root = temp_vault("bases");
    create_file(
        &root,
        "Alpha.md",
        br#"---
title: Alpha
status: active
priority: 2
tags: [book, sci-fi]
---
# Alpha
"#,
    );
    create_file(
        &root,
        "Beta.md",
        br#"---
title: Beta
status: done
priority: 1
tags: [book]
---
# Beta
"#,
    );
    create_file(
        &root,
        "Folder/Gamma.md",
        br#"---
title: <img src=x onerror=alert(1)>
status: active
priority: 3
---
# Gamma
"#,
    );
    create_file(
        &root,
        "Board.base",
        br#"filters:
  and:
    - file.ext == "md"
formulas:
  score: 'priority * 10 + 5'
  label: 'note["title"] + " (" + status + ")"'
  high: 'if(priority >= 3, "high", "low")'
  cycle: 'formula.cycle + 1'
properties:
  formula.label:
    displayName: Label
  formula.score:
    displayName: Score
  note.status:
    displayName: Status
views:
  - type: table
    name: Active limited
    filters:
      and:
        - status == "active"
        - '!file.hasTag("sci-fi")'
    order:
      - file.name
      - formula.label
      - formula.score
      - formula.high
      - note.status
    sort:
      - property: formula.score
        direction: DESC
    limit: 1
  - type: list
    name: Books by status
    filters: 'file.hasTag("book")'
    order:
      - file.name
      - note.status
    sort: file.name
    groupBy: status
  - type: cards
    name: In folder
    filters: 'file.inFolder("Folder") && file.name.contains("Gam")'
    order:
      - file.name
      - formula.label
      - file.folder
  - type: table
    name: List methods
    filters: 'file.tags.contains("book") && "Alpha".startsWith("Al") && file.name.lower().contains("a")'
    order:
      - file.name
      - formula.score
  - type: table
    name: Broken
    filters: 'formula.cycle > 0'
"#,
    );
    let state = ready_state(&root);
    let base_path = root.join("Board.base");

    let active = bases::render_base(&state, &base_path, Some(0));
    assert!(active.contains("Active limited"));
    assert!(active.contains("Showing 1 file"));
    assert!(active.contains("&lt;img src=x onerror=alert(1)&gt;"));
    assert!(!active.contains("<img src=x"));
    assert!(active.contains("Label"));
    assert!(active.contains("Score"));
    assert!(active.contains("35"));
    assert!(active.contains("high"));
    assert!(!active.contains("Alpha"));

    let books = bases::render_base(&state, &base_path, Some(1));
    assert!(books.contains("base-views"));
    assert!(books.contains("?view=0"));
    assert!(books.contains("?view=1"));
    assert!(books.contains("Books by status"));
    assert!(books.contains("base-list"));
    assert!(books.contains("base-group-title"));
    assert!(books.contains("active"));
    assert!(books.contains("done"));
    assert!(books.contains("Alpha"));
    assert!(books.contains("Beta"));
    assert!(!books.contains("Gamma"));
    let alpha_index = books.find("Alpha").unwrap();
    let beta_index = books.find("Beta").unwrap();
    assert!(
        alpha_index < beta_index,
        "sort should order Alpha before Beta"
    );

    let cards = render_base_view(&state, &base_path, "view=2");
    assert!(cards.contains("base-cards"));
    assert!(cards.contains("In folder"));
    assert!(cards.contains("Gamma"));
    assert!(cards.contains("class=\"base-card\""));
    assert!(cards.contains("&lt;img src=x"));
    assert!(!cards.contains("<img src=x"));

    let methods = bases::render_base(&state, &base_path, Some(3));
    assert!(methods.contains("List methods"));
    assert!(methods.contains("Alpha"));
    assert!(methods.contains("25"));

    let broken = bases::render_base(&state, &base_path, Some(4));
    assert!(broken.contains("base-warning"));
    assert!(broken.contains("Recursive formula"));

    fs::write(
        root.join("Broken.base"),
        "filters: '!!!'\nviews:\n  - type: table\n",
    )
    .unwrap();
    let broken_base = bases::render_base(&state, &root.join("Broken.base"), None);
    assert!(broken_base.contains("base-warning"));
    assert!(broken_base.contains("Invalid filter expression"));
    assert!(broken_base.contains("No files match this Base."));

    fs::write(root.join("Invalid.base"), "views: [\n").unwrap();
    let invalid_base = bases::render_base(&state, &root.join("Invalid.base"), None);
    assert!(invalid_base.contains("Invalid Base YAML"));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn property_bases_recursion_bom_warnings_and_size_caps() {
    let root = temp_vault("bases-regress");
    fs::write(
        root.join("Bom.md"),
        b"\xEF\xBB\xBF---\nstatus: open\ntitle: Bom Title\n---\n# Bom\n",
    )
    .unwrap();
    let deep_expression = format!("{}0", "true?1:".repeat(120));
    let deep = format!("filters: '{deep_expression}'\nviews:\n  - type: table\n");
    fs::write(root.join("Deep.base"), deep).unwrap();
    let mut chain = String::from("formulas:\n");
    for index in 0..80 {
        chain.push_str(&format!("  f{index}: 'formula.f{}'\n", index + 1));
    }
    chain.push_str("  f80: '1'\nfilters: 'formula.f0 > 0'\nviews:\n  - type: table\n");
    fs::write(root.join("Chain.base"), chain).unwrap();
    let long = format!(
        "filters: '{}1'\nviews:\n  - type: table\n",
        "1 + ".repeat(150)
    );
    fs::write(root.join("Long.base"), long).unwrap();
    fs::write(
        root.join("Division.base"),
        "formulas:\n  bad: '1 / 0'\nviews:\n  - type: table\n    order:\n      - file.name\n      - formula.bad\n",
    )
    .unwrap();
    fs::write(
        root.join("Parity.base"),
        "filters: 'note.status == \"open\"'\nviews:\n  - type: table\n    order:\n      - file.name\n      - note.title\n      - note.status\n",
    )
    .unwrap();
    fs::write(root.join("Huge.base"), vec![b'x'; 600_000]).unwrap();

    let mapped = parse_frontmatter_mapping("---\nstatus: open\ntitle: Bom Title\n---\n").unwrap();
    assert_eq!(mapped["status"].as_str(), Some("open"));
    let from_file = frontmatter_values_from_file(&root.join("Bom.md"));
    assert_eq!(from_file["status"].as_str(), Some("open"));

    let state = ready_state(&root);
    let deep_html = bases::render_base(&state, &root.join("Deep.base"), None);
    assert!(deep_html.contains("base-warning"));
    assert!(deep_html.contains("nested too deeply"));
    let chain_html = bases::render_base(&state, &root.join("Chain.base"), None);
    assert!(chain_html.contains("Formula nesting too deep"));
    let long_html = bases::render_base(&state, &root.join("Long.base"), None);
    assert!(long_html.contains("nested too deeply"));
    let div_html = bases::render_base(&state, &root.join("Division.base"), None);
    assert!(div_html.contains("base-warning"));
    assert!(div_html.contains("Division by zero"));
    let parity_html = bases::render_base(&state, &root.join("Parity.base"), None);
    assert!(parity_html.contains("Bom Title"), "{parity_html}");
    assert!(parity_html.contains(">open<"), "{parity_html}");
    let huge_html = bases::render_base(&state, &root.join("Huge.base"), None);
    assert!(huge_html.contains("Base file is too large"));

    let blob = "nested-content-".repeat(600);
    let note_source = format!("---\nblob:\n  - {blob}\n---\n# Big\n");
    let big_path = create_file(&root, "Big.md", note_source.as_bytes());
    let metadata = fs::metadata(&big_path).unwrap();
    let cache = Mutex::new(FrontmatterCache {
        limit: 512,
        ..FrontmatterCache::default()
    });
    let (properties, values) =
        cached_frontmatter_data(&big_path, &cache, metadata.len(), metadata.modified().ok());
    assert_eq!(properties.len(), 1);
    assert_eq!(values.len(), 1);
    let guard = cache.lock().unwrap();
    assert!(
        guard.entries.is_empty(),
        "oversized nested frontmatter should not be cached"
    );
    assert_eq!(guard.bytes, 0);

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn property_markdown_code_callout_and_task_edge_cases() {
    let multiline_code = "`one\n==two== %%comment%% ^blockid`\n";
    assert_eq!(preprocess_obsidian(multiline_code), multiline_code);

    let indented_code = "    ![[Target]]\n    [[Target]] #secret-tag [x](Target.md)\n";
    assert!(parse_raw_links(indented_code).is_empty());
    assert!(!extract_note_tags(indented_code, None).contains(&"secret-tag".to_string()));

    let quoted_fence = "> ```\n> [[Target]]\n> #secret-tag\n> [x](Target.md)\n> ```\n";
    assert!(parse_raw_links(quoted_fence).is_empty());
    assert!(!extract_note_tags(quoted_fence, None).contains(&"secret-tag".to_string()));

    let escaped_ticks = "\\`[[Target]]\\`";
    assert_eq!(parse_raw_links(escaped_ticks).len(), 1);
    let overmask = "`unclosed\n\n[[Target]] and ` later\n";
    assert_eq!(parse_raw_links(overmask).len(), 1);
    assert!(extract_note_tags("<a href=\"#section\">x</a>", None).is_empty());
    let html_tags: BTreeSet<String> = extract_note_tags(
        "<p color=#fff>Visible #real</p>\n<!-- #comment -->\n<div style=color:#abc></div>",
        None,
    )
    .into_iter()
    .collect();
    assert!(html_tags.contains("real"));
    assert!(!html_tags.contains("fff"));
    assert!(!html_tags.contains("abc"));
    assert!(!html_tags.contains("comment"));

    let root = temp_vault("markdown-code-render");
    create_file(&root, "Target.md", b"# Target\n");
    let index = VaultIndex::build(&root);
    let html = render_note(
        &root,
        &index,
        Path::new("Source.md"),
        "Source",
        "    ![[Target]]\n",
    );
    assert!(!html.contains("note-embed"));
    assert!(html.contains("[[Target]]"));

    let quoted_blank = render_markdown_fragment("> [!note]\n> body\n>\nOutside paragraph\n");
    assert!(quoted_blank.contains("body"));
    assert!(
        quoted_blank.contains("<p>Outside paragraph</p>"),
        "{quoted_blank}"
    );
    let outside = quoted_blank.find("Outside paragraph").unwrap();
    let before = &quoted_blank[..outside];
    assert_eq!(
        before.matches("<div").count(),
        before.matches("</div>").count(),
        "outside paragraph must be outside the callout: {quoted_blank}"
    );
    let heading_interrupt = render_markdown_fragment("> [!note]\n> body\n# Heading outside\n");
    assert!(
        heading_interrupt.contains("<h1>Heading outside</h1>"),
        "{heading_interrupt}"
    );
    let heading_pos = heading_interrupt.find("Heading outside").unwrap();
    let before_heading = &heading_interrupt[..heading_pos];
    assert_eq!(
        before_heading.matches("<div").count(),
        before_heading.matches("</div>").count(),
        "heading must be outside the callout: {heading_interrupt}"
    );

    let task_body = "- parent\n    - [ ] nested task\n1) [x] ordered paren\n2.  [ ] multi space\n\n    - [ ] indented code task\n```\n- [ ] fenced task\n```\n";
    let tasks = extract_note_tasks(task_body);
    let texts: Vec<&str> = tasks.iter().map(|task| task.text.as_str()).collect();
    assert!(texts.contains(&"nested task"), "{texts:?}");
    assert!(texts.contains(&"ordered paren"), "{texts:?}");
    assert!(texts.contains(&"multi space"), "{texts:?}");
    assert!(!texts.iter().any(|text| text.contains("indented code")));
    assert!(!texts.iter().any(|text| text.contains("fenced")));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn property_search_wildcards_modes_and_cache() {
    let root = temp_vault("search-regress");
    create_file(
        &root,
        "Alpha.md",
        b"# Alpha\n\nNeedle phrase Here\n\n- [ ] task alpha\n",
    );
    create_file(
        &root,
        "Beta.md",
        b"# Beta\n\nneedle phrase lower\n\n- [x] task beta\n",
    );
    let state = ready_state(&root);
    let snapshot = state.snapshot();
    let paths = |query: &str| -> Vec<String> {
        let json = parse_json(&search_snapshot_json(&root, &snapshot, query));
        json.get("results")
            .and_then(|value| value.as_sequence())
            .map(|results| {
                results
                    .iter()
                    .filter_map(|item| {
                        item.get("path")
                            .and_then(|path| path.as_str())
                            .map(str::to_string)
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let results = paths("content:need*");
    assert!(results.contains(&"Alpha.md".to_string()));
    assert!(results.contains(&"Beta.md".to_string()));
    let results = paths("task:*lph*");
    assert_eq!(results, vec!["Alpha.md".to_string()]);
    assert!(paths("match-case:file:a*").is_empty());
    assert!(paths("file:a*").contains(&"Alpha.md".to_string()));
    assert_eq!(
        paths("match-case:\"Needle phrase\""),
        vec!["Alpha.md".to_string()]
    );
    assert!(paths("match-case:true").is_empty());
    let results = paths("-(file:alpha)");
    assert!(!results.contains(&"Alpha.md".to_string()));
    assert!(results.contains(&"Beta.md".to_string()));

    let server = start_server_for_vault(&root, None, false, 0).unwrap();
    let port: u16 = server
        .url
        .trim_start_matches("http://127.0.0.1:")
        .trim_end_matches('/')
        .parse()
        .unwrap();
    for _ in 0..300 {
        let (status, _, body) = http_request_for_property(port, "GET", "/revision", &[], "");
        if status == 200 && body.contains("\"ready\":true") {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    let (status, _, first) = http_request_for_property(port, "GET", "/search?q=needle", &[], "");
    assert_eq!(status, 200);
    let (status, _, cached) = http_request_for_property(port, "GET", "/search?q=needle", &[], "");
    assert_eq!(status, 200);
    assert_eq!(first, cached);
    let (status, _, _) = http_request_for_property(
        port,
        "POST",
        "/api/note/Alpha%2Emd",
        &[
            ("X-VaultLite-Token", "test-token"),
            ("Content-Type", "text/plain"),
        ],
        "# Alpha\n\ngoodbye unique\n",
    );
    assert_eq!(status, 200);
    let (status, _, after) = http_request_for_property(port, "GET", "/search?q=needle", &[], "");
    assert_eq!(status, 200);
    assert!(!after.contains("\"path\":\"Alpha.md\""), "{after}");
    assert!(after.contains("\"path\":\"Beta.md\""), "{after}");
    drop(server);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn property_nav_empty_folders_and_file_response_sandbox() {
    let root = temp_vault("nav-dirs");
    create_file(&root, "Note.md", b"# Note\n");
    let state = ready_state(&root);
    assert!(!state.snapshot().nav_html.contains("EmptyFolder"));
    fs::create_dir(root.join("EmptyFolder")).unwrap();
    assert!(rebuild_snapshot(&state, true, false));
    assert!(state.snapshot().nav_html.contains("EmptyFolder"));
    fs::rename(root.join("EmptyFolder"), root.join("RenamedFolder")).unwrap();
    assert!(rebuild_snapshot(&state, true, false));
    let snapshot = state.snapshot();
    assert!(snapshot.nav_html.contains("RenamedFolder"));
    assert!(!snapshot.nav_html.contains("EmptyFolder"));
    fs::remove_dir(root.join("RenamedFolder")).unwrap();
    assert!(rebuild_snapshot(&state, true, false));
    assert!(!state.snapshot().nav_html.contains("RenamedFolder"));

    create_file(&root, "Home.md", b"# Home\n");
    create_file(
        &root,
        "evil.svg",
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><script/></svg>",
    );
    let server = start_server_for_vault(&root, Some("Home.md"), false, 0).unwrap();
    let port: u16 = server
        .url
        .trim_start_matches("http://127.0.0.1:")
        .trim_end_matches('/')
        .parse()
        .unwrap();
    for _ in 0..300 {
        let (status, _, body) = http_request_for_property(port, "GET", "/revision", &[], "");
        if status == 200 && body.contains("\"ready\":true") {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    let (status, headers, _) = http_request_for_property(port, "GET", "/asset/evil%2Esvg", &[], "");
    assert_eq!(status, 200);
    assert!(headers
        .get("content-security-policy")
        .is_some_and(|value| value.contains("sandbox") && value.contains("default-src 'none'")));
    assert_eq!(
        headers.get("x-content-type-options").map(String::as_str),
        Some("nosniff")
    );
    fs::remove_file(root.join("Home.md")).unwrap();
    let (status, _, body) = http_request_for_property(port, "GET", "/", &[], "");
    assert_eq!(
        status, 200,
        "missing index note should fall back to landing page"
    );
    assert!(body.contains("Browse folders and files"));
    let link = embed_open_link("safe", "\"><img src=x>", "\" onmouseover=\"alert(1)");
    assert!(!link.contains("\"><img"));
    assert!(!link.contains("\" onmouseover="));
    assert!(link.contains("&lt;img"));
    assert!(link.contains("&quot; onmouseover=&quot;"));
    drop(server);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn property_file_management_rejects_destination_symlinks_and_case_protected() {
    assert!(is_protected_relative(Path::new(".Obsidian/app.json")));
    assert!(is_protected_relative(Path::new(".GIT/config")));
    assert!(payload_relative(".Obsidian/app.json").is_err());
    assert!(payload_relative(".GIT/config").is_err());
    let root = temp_vault("files-symlink-dest");
    create_file(&root, "Note.md", b"# Note\n");
    fs::create_dir(root.join("Folder")).unwrap();
    assert!(create_vault_entry(&root, "note", ".Obsidian", "Blocked", None).is_err());
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(root.join("Note.md"), root.join("Alias.md")).unwrap();
        let error = rename_vault_entry(&root, "Note.md", "Alias.md").unwrap_err();
        assert!(error.contains("symlink"), "{error}");
        assert!(root.join("Note.md").is_file());
        assert!(fs::symlink_metadata(root.join("Alias.md"))
            .unwrap()
            .file_type()
            .is_symlink());
        symlink(root.join("Note.md"), root.join("Folder/Note.md")).unwrap();
        let error = move_vault_entry(&root, "Note.md", "Folder").unwrap_err();
        assert!(error.contains("symlink"), "{error}");
        assert!(root.join("Note.md").is_file());
        assert!(fs::symlink_metadata(root.join("Folder/Note.md"))
            .unwrap()
            .file_type()
            .is_symlink());
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn property_watch_interval_homepage_validation_and_archive_expiry() {
    assert_eq!(parse_watch_interval(None), 1000);
    assert_eq!(parse_watch_interval(Some("")), 1000);
    assert_eq!(parse_watch_interval(Some("not-a-number")), 1000);
    assert_eq!(parse_watch_interval(Some("0")), 100);
    assert_eq!(parse_watch_interval(Some("99")), 100);
    assert_eq!(parse_watch_interval(Some(" 250 ")), 250);
    assert_eq!(parse_watch_interval(Some("1000")), 1000);

    let root = temp_vault("homepage-validation");
    create_file(&root, "Home.md", b"# Home\n");
    create_file(&root, "Note.markdown", b"# Note\n");
    create_file(&root, ".obsidian/Home.md", b"# Hidden\n");
    create_file(&root, "sub/Child.md", b"# Child\n");
    assert_eq!(
        validate_index_arg(&root, "Home.md").unwrap(),
        PathBuf::from("Home.md")
    );
    assert!(validate_index_arg(&root, "Note.markdown").is_ok());
    assert!(validate_index_arg(&root, "sub/Child.md").is_ok());
    for invalid in [
        "",
        "../outside.md",
        "/etc/passwd",
        ".obsidian/Home.md",
        "Missing.md",
        "sub",
    ] {
        assert!(
            validate_index_arg(&root, invalid).is_err(),
            "accepted {invalid:?}"
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let outside = temp_vault("homepage-outside");
        create_file(&outside, "Outside.md", b"# Outside\n");
        symlink(outside.join("Outside.md"), root.join("Link.md")).unwrap();
        assert!(validate_index_arg(&root, "Link.md").is_err());
        let _ = fs::remove_dir_all(&outside);
    }

    let state = ready_state(&root);
    let archive_path = root.join("archive.zip");
    fs::write(&archive_path, b"zip").unwrap();
    let job = Arc::new(Mutex::new(ArchiveJob {
        filename: "archive.zip".into(),
        path: archive_path.clone(),
        stage: "ready".into(),
        files_done: 0,
        files_total: 0,
        bytes_done: 0,
        bytes_total: 0,
        archive_bytes: 0,
        error: None,
        created: SystemTime::now() - Duration::from_secs(7200),
        cancel_requested: false,
    }));
    state
        .archive_jobs
        .lock()
        .unwrap()
        .insert("expired".into(), job);
    cleanup_archive_jobs(&state);
    assert!(!archive_path.exists());
    assert!(!state.archive_jobs.lock().unwrap().contains_key("expired"));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn property_raw_html_pass_through_and_generated_fields_escape() {
    let rendered = render_plain_markdown("<b data-x=\"1\">raw html</b>\n");
    assert!(rendered.contains("<b data-x=\"1\">raw html</b>"));
    let escaped = esc("<b onclick=\"x\">&\"</b>");
    assert!(escaped.contains("&lt;b"));
    assert!(!escaped.contains('<'));
    assert!(!escaped.contains('>'));
    let json = json_string("<script>\"</script>");
    assert!(!json.contains("</script>"));
    assert!(json.contains("\\u003c"));
}

#[test]
fn property_default_bind_is_loopback_and_api_remote_guard() {
    assert_eq!(bind_host(false), "127.0.0.1");
    assert_eq!(bind_host(true), "0.0.0.0");
    assert!("127.0.0.1".parse::<IpAddr>().unwrap().is_loopback());
    assert!(!"0.0.0.0".parse::<IpAddr>().unwrap().is_loopback());
    assert!(!"192.168.1.5".parse::<IpAddr>().unwrap().is_loopback());
    assert!("::1".parse::<IpAddr>().unwrap().is_loopback());
}

#[test]
fn property_search_line_block_section_and_regex_operators() {
    let root = temp_vault("search-scopes");
    create_file(&root, "Line.md", b"alpha beta together\n");
    create_file(&root, "DifferentLines.md", b"alpha first\nbeta second\n");
    create_file(&root, "Block.md", b"blockalpha\nblockbeta\n");
    create_file(
        &root,
        "ListBlock.md",
        b"- listalpha item\n  - listbeta child\n- unrelated item\n",
    );
    create_file(&root, "DifferentLists.md", b"- onealpha\n- twobeta\n");
    create_file(&root, "SectionNo.md", b"# A\n\nsectone\n\n# B\n\nsecttwo\n");
    create_file(&root, "SectionYes.md", b"# A\n\nsectone\n\nsecttwo\n");
    create_file(
        &root,
        "Regex.md",
        "Date 2026-12-28, CAT and foo bar, slash foo/bar.\n".as_bytes(),
    );
    create_file(&root, "Case.md", b"cat lowercase only\n");
    let state = ready_state(&root);
    let snapshot = state.snapshot();
    let paths = |query: &str| -> Vec<String> {
        let json = parse_json(&search_snapshot_json(&root, &snapshot, query));
        json.get("results")
            .and_then(|value| value.as_sequence())
            .map(|results| {
                results
                    .iter()
                    .filter_map(|item| {
                        item.get("path")
                            .and_then(|path| path.as_str())
                            .map(str::to_string)
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let contains = |list: &[String], path: &str| list.iter().any(|item| item == path);

    let results = paths("line:(alpha beta)");
    assert!(contains(&results, "Line.md"));
    assert!(!contains(&results, "DifferentLines.md"));
    assert!(!contains(&results, "SectionYes.md"));

    let results = paths("block:(blockalpha blockbeta)");
    assert_eq!(results, vec!["Block.md"]);
    let results = paths("block:(listalpha listbeta)");
    assert_eq!(results, vec!["ListBlock.md"]);
    let results = paths("block:(onealpha twobeta)");
    assert!(!contains(&results, "DifferentLists.md"));

    let results = paths("section:(sectone secttwo)");
    assert!(contains(&results, "SectionYes.md"));
    assert!(!contains(&results, "SectionNo.md"));
    let results = paths("block:listalpha");
    assert_eq!(results, vec!["ListBlock.md"]);
    let results = paths("-line:(alpha beta)");
    assert!(!contains(&results, "Line.md"));
    assert!(contains(&results, "DifferentLines.md"));

    let results = paths("/2026-\\d{2}-\\d{2}/");
    assert_eq!(results, vec!["Regex.md"]);
    let results = paths("content:/foo bar/");
    assert_eq!(results, vec!["Regex.md"]);
    let results = paths("content:/foo\\/bar/");
    assert_eq!(results, vec!["Regex.md"]);
    let results = paths("path:/^Regex\\.md$/");
    assert_eq!(results, vec!["Regex.md"]);
    let results = paths("match-case:/CAT/");
    assert_eq!(results, vec!["Regex.md"]);
    let results = paths("ignore-case:/cat/");
    assert!(contains(&results, "Regex.md"));
    assert!(contains(&results, "Case.md"));
    let results = paths("line:(alpha /bet/)");
    assert_eq!(results, vec!["Line.md"]);
    let results = paths("/(/");
    assert!(
        results.is_empty(),
        "invalid regex should simply match nothing"
    );
    let json = parse_json(&search_snapshot_json(
        &root,
        &snapshot,
        "/2026-\\d{2}-\\d{2}/",
    ));
    let terms = json
        .get("terms")
        .and_then(|value| value.as_sequence())
        .cloned()
        .unwrap_or_default();
    assert!(
        terms.is_empty(),
        "regex tokens should not be plain highlight terms"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn property_block_embed_includes_nested_bullets_in_place() {
    let root = temp_vault("block-embed");
    create_file(
        &root,
        "Target.md",
        b"# Target\n\n- ROOTBULLET item\n  - PARENTBULLET item\n    - TARGETBULLET item ^nested\n      - CHILDONEBULLET\n      - CHILDTWOBULLET\n    - SIBLINGSAMEBULLET\n- ROOTSIBLINGBULLET\n",
    );
    create_file(
        &root,
        "Ref.md",
        b"BEFOREMARK paragraph.\n\n![[Target#^nested]]\n\nAFTERMARK paragraph.\n",
    );
    let index = VaultIndex::build(&root);
    let source = fs::read_to_string(root.join("Ref.md")).unwrap();
    let html = render_note(&root, &index, Path::new("Ref.md"), "Ref", &source);
    let before = html.find("BEFOREMARK").unwrap();
    let embed_at = html.find("class=\"note-embed\"").unwrap();
    let target = html.find("TARGETBULLET").unwrap();
    let child_one = html.find("CHILDONEBULLET").unwrap();
    let child_two = html.find("CHILDTWOBULLET").unwrap();
    let after = html.find("AFTERMARK").unwrap();
    assert!(before < embed_at && embed_at < target);
    assert!(target < child_one && child_one < child_two && child_two < after);
    assert!(!html.contains("ROOTBULLET"));
    assert!(!html.contains("PARENTBULLET"));
    assert!(!html.contains("SIBLINGSAMEBULLET"));
    assert!(!html.contains("ROOTSIBLINGBULLET"));
    assert!(!html.contains("id=\"^nested\""));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn property_archive_folders_targets_regex_and_cleanup() {
    let root = temp_vault("archive-folders");
    create_file(&root, "Notes/A.md", b"a");
    create_file(&root, "Notes/Sub/B.png", b"b");
    create_file(&root, "Notes/Sub/ignore.tmp", b"tmp");
    create_file(&root, "Projects/C.md", b"c");
    create_file(&root, "Projects/Sub/D.pdf", b"d");
    create_file(&root, "Other/E.md", b"e");
    create_file(&root, "Archive/Skip/F.md", b"f");
    create_file(&root, "Archive/Keep/G.md", b"g");
    create_file(&root, ".obsidian/app.json", b"{}");

    let build_names = |filter: ArchiveFilter| -> Vec<String> {
        let out_dir = temp_vault("archive-folders-out");
        let output = out_dir.join("out.zip");
        let job = Arc::new(Mutex::new(ArchiveJob {
            filename: "out.zip".into(),
            path: output.clone(),
            stage: "scanning".into(),
            files_done: 0,
            files_total: 0,
            bytes_done: 0,
            bytes_total: 0,
            archive_bytes: 0,
            error: None,
            created: SystemTime::now(),
            cancel_requested: false,
        }));
        build_archive(&root, &filter, &output, &job).unwrap();
        let bytes = fs::read(&output).unwrap();
        let entries = read_stored_zip(&bytes);
        let _ = fs::remove_dir_all(&out_dir);
        entries.into_keys().collect()
    };

    let filter = ArchiveFilter::from_request_full(
        "custom",
        "/^(md|png|pdf)$/ tmp|log",
        "tmp",
        "Notes /^Projects\\//",
        "/^Projects\\/Sub$/",
        None,
    )
    .unwrap();
    let names = build_names(filter);
    assert_eq!(
        names,
        vec!["Notes/A.md", "Notes/Sub/B.png", "Projects/C.md"]
    );

    let filter =
        ArchiveFilter::from_request_full("custom", "", "", "", "Archive/Skip", None).unwrap();
    let names = build_names(filter);
    assert!(!names.iter().any(|name| name.starts_with("Archive/Skip")));
    assert!(names.iter().any(|name| name == "Archive/Keep/G.md"));
    assert!(names.iter().any(|name| name == ".obsidian/app.json"));

    let filter = ArchiveFilter::from_request_full("whole", "", "", "", "", Some("Notes")).unwrap();
    let names = build_names(filter);
    assert!(names.iter().all(|name| name.starts_with("Notes/")));
    assert!(names.contains(&"Notes/A.md".to_string()));
    assert!(names.contains(&"Notes/Sub/B.png".to_string()));

    let filter =
        ArchiveFilter::from_request_full("whole", "", "", "", "", Some("Projects/C.md")).unwrap();
    assert_eq!(build_names(filter), vec!["Projects/C.md"]);

    assert!(ArchiveFilter::from_request_full("custom", "/(/", "", "", "", None).is_err());
    assert!(ArchiveFilter::from_request_full("custom", "", "", "/(/", "", None).is_err());
    assert!(ArchiveFilter::from_request_full("whole", "", "", "", "", Some("../outside")).is_err());
    assert!(resolve_archive_target(&root, "../outside").is_err());
    assert!(resolve_archive_target(&root, "Missing").is_err());

    // Errors during archive creation must not leave a partial ZIP behind.
    let out_dir = temp_vault("archive-error-out");
    let output = out_dir.join("partial.zip");
    let filter = ArchiveFilter::from_request("notes", "", "").unwrap();
    let job = Arc::new(Mutex::new(ArchiveJob {
        filename: "partial.zip".into(),
        path: output.clone(),
        stage: "scanning".into(),
        files_done: 0,
        files_total: 0,
        bytes_done: 0,
        bytes_total: 0,
        archive_bytes: 0,
        error: None,
        created: SystemTime::now(),
        cancel_requested: true,
    }));
    assert!(build_archive(&root, &filter, &output, &job).is_err());
    assert!(!output.exists());
    let _ = fs::remove_dir_all(&out_dir);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn property_remote_write_guard_and_config_flags() {
    assert!(api_remote_access_allowed(true, false, "/api/note/Note.md"));
    assert!(!api_remote_access_allowed(
        false,
        false,
        "/api/note/Note.md"
    ));
    assert!(api_remote_access_allowed(false, true, "/api/note/Note.md"));
    assert!(api_remote_access_allowed(false, true, "/api/files/create"));
    assert!(!api_remote_access_allowed(false, true, "/api/quit"));
    assert!(!api_remote_access_allowed(false, true, "/api/archive"));
    assert!(!api_remote_access_allowed(false, true, "/api/commands"));
    assert!(!api_remote_access_allowed(false, true, "/api/startup-qr"));
    let enabled = UiConfig::default().to_json_with_options_full("Test", "tok", false, true);
    assert!(enabled.contains("\"allowRemoteWrite\":true"));
    let disabled = UiConfig::default().to_json_with_options_full("Test", "tok", false, false);
    assert!(disabled.contains("\"allowRemoteWrite\":false"));
    let root = temp_vault("remote-write-info");
    create_file(&root, "Note.md", b"# Note\n");
    let token = "tok".to_string();
    let config = UiConfig::default().to_json_with_options_full("Test", &token, false, true);
    let state = empty_app_state_with_full_options(root.clone(), None, token, config, false, true);
    set_server_urls(
        &state,
        "https://127.0.0.1:1234/".into(),
        Some("https://192.168.1.25:1234/".into()),
    );
    let info = network_info_json(&state);
    assert!(info.contains("\"allowRemoteWrite\":true"));
    assert!(info.contains("\"lanUrl\":\"https://192.168.1.25:1234/\""));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn property_embedded_headings_and_link_fragments_are_not_tags() {
    let body = "# Heading One\n\nReal #tag and #nested/tag with (#paren)\n\n![[note#heading]]\n[[note#heading|alias]]\n![[#heading]]\n[[#heading]]\n[[#heading|self alias]]\n[[Folder/Note#Sub Heading]]\n[markdown](Note.md#section)\n[angle](<#fragment>)\n![image](Folder/Image.png#frag)\n<https://example.com/#autolink>\n[label]: Note.md#ref\n\n## Another Heading\n\n#end\n";
    let tags: BTreeSet<String> = extract_note_tags(body, None).into_iter().collect();
    let expected: BTreeSet<String> = ["end", "nested/tag", "paren", "tag"]
        .into_iter()
        .map(String::from)
        .collect();
    assert_eq!(tags, expected);

    let mapping: serde_yaml::Mapping =
        serde_yaml::from_str("tags:\n  - frontmatter-tag\n").unwrap();
    let tags: BTreeSet<String> = extract_note_tags(
        "Body #inline and [[note#heading]] and [x](Note.md#fragment)\n",
        Some(&mapping),
    )
    .into_iter()
    .collect();
    assert!(tags.contains("frontmatter-tag"));
    assert!(tags.contains("inline"));
    assert!(!tags.contains("heading"));
    assert!(!tags.contains("fragment"));
}

#[test]
fn property_qr_is_lan_only_download_target_and_startup_once() {
    let root = temp_vault("prop-qr");
    create_file(&root, "Folder/Deep.md", b"# Deep\n");
    create_file(&root, "Secret.txt", b"secret");
    let state = ready_state(&root);
    set_server_urls(&state, "http://127.0.0.1:8080/".into(), None);
    assert_eq!(qr_target(&state), None);
    assert_eq!(qr_svg_target(&state, ""), None);
    assert_eq!(startup_qr_json(&state), "{\"show\":false}");
    assert!(!claim_startup_qr(&state));

    let lan = "http://192.168.1.25:8080/".to_string();
    set_server_urls(&state, "http://127.0.0.1:8080/".into(), Some(lan.clone()));
    assert_eq!(qr_target(&state), Some(lan.clone()));
    assert_eq!(qr_svg_target(&state, ""), Some(lan.clone()));
    assert_eq!(qr_svg_target(&state, "t=123"), Some(lan.clone()));
    assert_eq!(
        qr_svg_target(&state, "t=123&download=Folder%2FDeep%2Emd"),
        Some(format!("{lan}download/Folder%2FDeep%2Emd"))
    );
    assert_eq!(
        qr_svg_target(&state, "download=Folder%2FDeep%2Emd&t=123"),
        Some(format!("{lan}download/Folder%2FDeep%2Emd"))
    );
    assert_eq!(
        qr_svg_target(&state, "download=Secret%2Etxt"),
        Some(format!("{lan}download/Secret%2Etxt"))
    );
    for invalid in [
        "download",
        "download=",
        "download=Missing%2Emd",
        "download=Folder",
        "download=..%2FSecret%2Etxt",
        "download=%2Fetc%2Fpasswd",
        "download=Folder%2F..%2FSecret%2Etxt",
        "download=Folder%2FDeep%2Emd%00",
    ] {
        assert_eq!(qr_svg_target(&state, invalid), None, "{invalid}");
    }
    assert!(qr_svg_for(qr_target(&state).as_deref().unwrap()).is_some());
    assert_eq!(startup_qr_json(&state), "{\"show\":true}");
    assert_eq!(startup_qr_json(&state), "{\"show\":false}");
    assert!(!claim_startup_qr(&state));
    assert!(state.startup_qr_shown.load(Ordering::Acquire));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn property_qr_http_routes_require_lan_and_startup_qr_is_single_use() {
    let root = temp_vault("prop-qr-http");
    create_file(&root, "Folder/Deep.md", b"# Deep\n");
    let Ok(server) = start_server_for_vault(&root, None, true, 0) else {
        let _ = fs::remove_dir_all(&root);
        return;
    };
    let port: u16 = server
        .url
        .trim_start_matches("http://127.0.0.1:")
        .trim_end_matches('/')
        .parse()
        .unwrap();
    let (status, _, body) = http_request_for_property(
        port,
        "POST",
        "/api/startup-qr",
        &[("X-VaultLite-Token", "test-token")],
        "",
    );
    assert_eq!(status, 200);
    if let Some(lan) = &server.lan_url {
        assert_eq!(body, "{\"show\":true}");
        let (status, _, body) = http_request_for_property(
            port,
            "POST",
            "/api/startup-qr",
            &[("X-VaultLite-Token", "test-token")],
            "",
        );
        assert_eq!(status, 200);
        assert_eq!(body, "{\"show\":false}");
        let (status, headers, body) = http_request_for_property(port, "GET", "/qr.svg", &[], "");
        assert_eq!(status, 200);
        assert!(headers
            .get("content-type")
            .is_some_and(|value| value.starts_with("image/svg+xml")));
        assert!(body.starts_with("<svg"));
        assert!(body.contains("<path"));
        let (status, _, body) = http_request_for_property(port, "GET", "/qr", &[], "");
        assert_eq!(status, 200);
        assert!(body.contains("Scan to open VaultLite"));
        assert!(body.contains(lan));
        let (status, headers, body) = http_request_for_property(
            port,
            "GET",
            "/qr.svg?t=1&download=Folder%2FDeep%2Emd",
            &[],
            "",
        );
        assert_eq!(status, 200);
        assert!(headers
            .get("content-type")
            .is_some_and(|value| value.starts_with("image/svg+xml")));
        assert!(body.starts_with("<svg"));
        let (status, _, _) = http_request_for_property(
            port,
            "GET",
            "/qr.svg?download=Folder%2FMissing%2Emd",
            &[],
            "",
        );
        assert_eq!(status, 404);
    } else {
        assert_eq!(body, "{\"show\":false}");
        let (status, _, body) = http_request_for_property(port, "GET", "/qr.svg", &[], "");
        assert_eq!(status, 404);
        assert!(body.contains("LAN access is not enabled"));
    }
    drop(server);
    let _ = fs::remove_dir_all(&root);
}
