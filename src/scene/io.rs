use crate::scene::SceneFile;
use std::fs::{read_to_string, write};
use std::io::ErrorKind;

const SCENE_PATH: &str = "scene.tm";

pub fn load_or_create_scene() -> color_eyre::Result<SceneFile> {
    match read_to_string(SCENE_PATH) {
        Ok(scene_file) => return Ok(serde_json::from_str(&scene_file)?),
        Err(err) if err.kind() == ErrorKind::NotFound => {
            let scene = SceneFile::default_torus_grid();
            save_scene(&scene)?;
            return Ok(scene);
        }
        Err(err) => return Err(err.into()),
    }
}

pub fn save_scene(scene: &SceneFile) -> color_eyre::Result<()> {
    let scene_file_content = serde_json::to_string_pretty(scene)?;
    write(SCENE_PATH, scene_file_content)?;
    return Ok(());
}
