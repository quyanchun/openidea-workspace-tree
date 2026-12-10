use openidea_plugin::host;
use serde_json::Value;

pub fn detect(path: &str) -> Option<&'static str> {
    let project = host::project_of(path)?;
    if project.root().ok()?.trim_end_matches(['/', '\\']) != path {
        return None;
    }
    let stat = |name: &str| project.stat(name).ok();
    let read = |name: &str| {
        if stat(name)?.size > 128 * 1024 {
            return None;
        }
        project.read_file(name).ok()
    };
    if stat("project.config.json").is_some()
        && (stat("app.json").is_some() || stat("miniprogram").is_some())
    {
        return Some("小程序");
    }
    let manifest = read("package.json");
    if let Some(package) = manifest.as_deref() {
        if let Some(label) = js_stack(package) {
            return Some(label);
        }
        let workspace = stat("pnpm-workspace.yaml").is_some()
            || serde_json::from_str::<Value>(package)
                .is_ok_and(|value| value.get("workspaces").is_some());
        if workspace {
            let mut best = None;
            for base in ["apps", "packages"] {
                let files = project
                    .find_files(&format!("{base}/*/package.json"), 16)
                    .unwrap_or_default();
                for file in files {
                    if let Some(label) = read(&file).as_deref().and_then(js_stack)
                        && best.is_none_or(|current| stack_rank(label) > stack_rank(current))
                    {
                        best = Some(label);
                    }
                }
            }
            if best.is_some() {
                return best;
            }
        }
    }
    if let Some(pom) = read("pom.xml") {
        return Some(if pom.contains("spring-boot") {
            "Spring Boot"
        } else {
            "Maven"
        });
    }
    for (file, technology) in [
        ("build.gradle", "Gradle"),
        ("build.gradle.kts", "Gradle"),
        ("pyproject.toml", "Python"),
        ("requirements.txt", "Python"),
        ("go.mod", "Go"),
        ("Cargo.toml", "Rust"),
        ("composer.json", "PHP"),
    ] {
        if stat(file).is_some() {
            return Some(technology);
        }
    }
    manifest.map(|_| "Node.js")
}

fn stack_rank(label: &str) -> u8 {
    match label {
        "Next.js" | "Nuxt" | "Electron" | "React Native" | "uni-app" | "Taro" => 2,
        _ => 1,
    }
}

fn js_stack(text: &str) -> Option<&'static str> {
    let value: Value = serde_json::from_str(text).ok()?;
    for (dependency, label) in [
        ("@dcloudio/uni-app", "uni-app"),
        ("@tarojs/taro", "Taro"),
        ("next", "Next.js"),
        ("nuxt", "Nuxt"),
        ("electron", "Electron"),
        ("vue", "Vue"),
        ("react-native", "React Native"),
        ("react", "React"),
        ("@angular/core", "Angular"),
        ("svelte", "Svelte"),
        ("@nestjs/core", "NestJS"),
    ] {
        if ["dependencies", "devDependencies", "peerDependencies"]
            .iter()
            .any(|section| value[*section].get(dependency).is_some())
        {
            return Some(label);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use openidea_plugin::mock::MockHost;

    use super::{detect, js_stack};

    #[test]
    fn reads_open_project_workspaces_without_external_directory_access() {
        let mock = MockHost::install().with_capabilities(&["project.read"]);
        mock.add_project("/work/monorepo");
        mock.add_file("package.json", r#"{"workspaces":["apps/*"]}"#);
        mock.add_file(
            "/work/monorepo/apps/ui/package.json",
            r#"{"dependencies":{"next":"1"}}"#,
        );
        mock.add_external_file(
            "/work/closed/package.json",
            r#"{"dependencies":{"vue":"3"}}"#,
        );

        assert_eq!(detect("/work/monorepo"), Some("Next.js"));
        assert_eq!(detect("/work/monorepo/apps/ui"), None);
        assert_eq!(detect("/work/closed"), None);
    }

    #[test]
    fn distinguishes_frameworks_from_their_underlying_runtime() {
        assert_eq!(
            js_stack(r#"{"dependencies":{"next":"1","react":"1"}}"#),
            Some("Next.js")
        );
        assert_eq!(js_stack(r#"{"devDependencies":{"vue":"3"}}"#), Some("Vue"));
        assert_eq!(
            js_stack(r#"{"dependencies":{"react":"19"}}"#),
            Some("React")
        );
        assert_eq!(js_stack("{malformed"), None);
    }
}
