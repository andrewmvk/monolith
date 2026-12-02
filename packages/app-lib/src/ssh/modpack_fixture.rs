use super::sftp::SftpClient;
use super::test_sftp::CWD;
use super::tests::{Behavior, TestServer, connected_client, start_server};
use crate::api::ssh_content::SshWorkspace;
use crate::modpack_history::model::ContentItem;
use std::path::PathBuf;
use std::sync::Arc;

pub struct SftpFixture {
    pub server: TestServer,
    pub client: Arc<SftpClient>,
}

impl SftpFixture {
    pub async fn new() -> Self {
        let server = start_server(Behavior::default()).await;
        let client = Arc::new(connected_client(&server).await.unwrap());
        Self { server, client }
    }

    pub fn path(&self, relative: &str) -> PathBuf {
        self.server
            .fs
            .host_path(&format!("{CWD}/{}", relative.trim_start_matches('/')))
    }

    pub fn write(&self, relative: &str, contents: &[u8]) {
        let path = self.path(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }

    pub fn read(&self, relative: &str) -> Option<Vec<u8>> {
        std::fs::read(self.path(relative)).ok()
    }

    pub fn exists(&self, relative: &str) -> bool {
        self.path(relative).exists()
    }

    pub fn remove(&self, relative: &str) {
        std::fs::remove_file(self.path(relative)).unwrap();
    }

    pub fn workspace(&self, content: Vec<ContentItem>) -> SshWorkspace {
        SshWorkspace::new(self.client.clone(), content)
    }
}
