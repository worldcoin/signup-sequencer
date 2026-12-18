use std::net::SocketAddr;
use std::str::FromStr;
use std::sync::Arc;

use postgres_docker_utils::DockerContainer;
use semaphore_rs::poseidon_tree::Proof;
use tempfile::TempDir;
use testcontainers::clients::Cli;

use crate::app::App;
use crate::config::{
    default, AppConfig, AuthMode, Config, DatabaseConfig, OffchainModeConfig, ServerConfig,
    ServiceConfig, TreeConfig,
};
use crate::database::methods::DbMethods;
use crate::database::IsolationLevel;
use crate::identity_tree::db_sync::sync_tree;
use crate::identity_tree::{Hash, TreeVersionReadOps};
use crate::utils::secret::SecretUrl;

pub(super) async fn setup_app(
    docker: &Cli,
) -> anyhow::Result<(Arc<App>, DockerContainer<'_>, TempDir)> {
    let (db_config, db_container) = setup_db(docker).await?;

    let temp_dir = tempfile::tempdir()?;

    let config = Config {
        app: AppConfig {
            provers_urls: vec![].into(),
            tree_modify_interval: default::tree_modify_interval(),
            tree_sync_interval: default::tree_sync_interval(),
            batch_insertion_timeout: default::batch_insertion_timeout(),
            batch_deletion_timeout: default::batch_deletion_timeout(),
            min_batch_deletion_size: default::min_batch_deletion_size(),
            scanning_window_size: default::scanning_window_size(),
            scanning_chain_head_offset: default::scanning_chain_head_offset(),
            time_between_scans: default::time_between_scans(),
            monitored_txs_capacity: default::monitored_txs_capacity(),
            shutdown_timeout: default::shutdown_timeout(),
            shutdown_delay: default::shutdown_delay(),
        },
        tree: TreeConfig {
            tree_depth: default::tree_depth(),
            dense_tree_prefix_depth: 8,
            tree_gc_threshold: default::tree_gc_threshold(),
            cache_file: temp_dir
                .path()
                .join("testfile")
                .to_str()
                .unwrap()
                .to_string(),
            force_cache_purge: default::force_cache_purge(),
            initial_leaf_value: default::initial_leaf_value(),
        },
        network: None,
        providers: None,
        relayer: None,
        database: db_config,
        server: ServerConfig {
            address: SocketAddr::from(([127, 0, 0, 1], 0)),
            serve_timeout: default::serve_timeout(),
            auth_mode: AuthMode::Disabled,
            basic_auth_credentials: Default::default(),
            authorized_keys: Default::default(),
        },
        service: ServiceConfig::default(),
        offchain_mode: OffchainModeConfig { enabled: true },
    };

    let app = App::new(config).await?;

    app.clone().init_tree().await?;

    Ok((app, db_container, temp_dir))
}

async fn setup_db(docker: &Cli) -> anyhow::Result<(DatabaseConfig, DockerContainer<'_>)> {
    let db_container = postgres_docker_utils::setup(docker).await?;
    let url = format!(
        "postgres://postgres:postgres@{}/database",
        db_container.address()
    );

    let db_config = DatabaseConfig {
        database: SecretUrl::from_str(&url)?,
        migrate: true,
        max_connections: 1,
    };

    Ok((db_config, db_container))
}

pub(super) async fn add_identity(app: Arc<App>, commitment: &str) -> anyhow::Result<()> {
    app.database
        .insert_unprocessed_identity(Hash::from_str(commitment)?)
        .await?;

    Ok(())
}

pub(super) async fn pending_identity(
    app: Arc<App>,
    commitment: &str,
) -> anyhow::Result<(Hash, Proof)> {
    let commitment = Hash::from_str(commitment)?;
    let (pre_root, res) = {
        let tree_state = app.tree_state().await?;
        let tree = tree_state.latest_tree();
        (tree.get_root(), tree.simulate_append_many(&[commitment]))
    };
    let (root, proof, leaf_index) = res.first().unwrap();

    app.database
        .insert_pending_identity(*leaf_index, &commitment, None, root, &pre_root)
        .await?;

    app.database.trim_unprocessed().await?;

    {
        let mut tx = app
            .database
            .begin_tx(IsolationLevel::RepeatableRead)
            .await?;
        sync_tree(&mut tx, &app.tree_state().await?).await?;
        tx.commit().await?;
    }

    Ok((*root, proof.clone()))
}
