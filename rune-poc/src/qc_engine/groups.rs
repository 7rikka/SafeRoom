//! 主线 `groups::GroupStore` 的只读兼容层，让 `qc::plan` 能感知合集作用域。

use std::path::{Path, PathBuf};

#[derive(Clone, Default)]
pub struct GroupsFile {
    pub version: u32,
    pub groups: Vec<crate::groups::Group>,
}

pub struct GroupStore {
    mods_dir: PathBuf,
}

impl GroupStore {
    pub fn load(mods_dir: &Path) -> Self {
        GroupStore {
            mods_dir: mods_dir.to_path_buf(),
        }
    }

    pub fn snapshot(&self) -> GroupsFile {
        GroupsFile {
            version: 1,
            groups: crate::groups::load(&self.mods_dir),
        }
    }
}
