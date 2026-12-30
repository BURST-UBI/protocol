//! Real signed governance over RPC/P2P. Short timelines are isolated to this fixture.
use burst_governance::GovernableParam;
use burst_node::NodeConfig;
use burst_store::meta::MetaStore;
use burst_transactions::{governance::GovernanceVote, Transaction};
use burst_types::{NetworkId, Timestamp, TxHash};
use burst_wallet_core::{
    signed_client::parse_hash, transaction_builder::build_governance_vote_tx, NodeClient,
};
use serde_json::{json, Value};
use std::time::Duration;

#[path = "../support/running_node.rs"]
mod running_node;
use running_node::RunningNode;

async fn wait_phase(clients: &[NodeClient], hash: &str, phase: &str) {
    let mut last = vec![String::new(); clients.len()];
    let result = tokio::time::timeout(Duration::from_secs(100), async {
        loop {
            let mut ready = true;
            for (index, client) in clients.iter().enumerate() {
                let proposal = client
                    .rpc_call("governance_proposal_info", json!({"hash":hash}))
                    .await;
                last[index] = format!("{proposal:?}");
                ready &= proposal.is_ok_and(|value| value["phase"] == phase);
            }
            if ready {
                return;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await;
    if result.is_err() {
        for (index, client) in clients.iter().enumerate() {
            eprintln!(
                "node {index} peers: {:?}",
                client.rpc_call("peers", json!({})).await
            );
            let creator =
                burst_crypto::derive_address(&burst_crypto::keypair_from_seed(&[0; 32]).public);
            eprintln!(
                "node {index} account head: {:?}",
                client.signing_state(&creator).await.map(|state| state.head)
            );
        }
    }
    assert!(
        result.is_ok(),
        "governance {hash} never reached {phase}: {last:?}"
    );
}

async fn wait_ready(clients: &[NodeClient], nodes: &[RunningNode]) {
    let mut status = vec![String::new(); clients.len()];
    let ready = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let mut all_ready = true;
            for (i, client) in clients.iter().enumerate() {
                assert!(
                    !nodes[i].is_finished(),
                    "node {i} exited before RPC readiness"
                );
                match client.rpc_call("peers", json!({})).await {
                    Ok(value) if value["count"].as_u64().is_some_and(|n| n > 0) => {
                        status[i] = "ready".into()
                    }
                    result => {
                        status[i] = format!("{result:?}");
                        all_ready = false;
                    }
                }
            }
            if all_ready {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    assert!(
        ready.is_ok(),
        "node RPC/peer readiness timed out: {status:?}"
    );
}

async fn change_rate(clients: &[NodeClient], keys: &burst_types::KeyPair, rate: u128) -> String {
    change_parameter(clients, keys, GovernableParam::BrnRate, rate).await
}

async fn change_parameter(
    clients: &[NodeClient],
    keys: &burst_types::KeyPair,
    param: GovernableParam,
    value: u128,
) -> String {
    let address = burst_crypto::derive_address(&keys.public);
    change_parameter_for(clients, keys, &address, param, value).await
}

async fn change_parameter_for(
    clients: &[NodeClient],
    keys: &burst_types::KeyPair,
    address: &burst_types::WalletAddress,
    param: GovernableParam,
    value: u128,
) -> String {
    let submitted = clients[0]
        .propose_parameter_signed(keys, param.clone(), value)
        .await
        .unwrap();
    let id = parse_hash(&submitted.hash).unwrap().into_tx_hash();
    let support = clients[0]
        .endorse_proposal_signed(keys, id, 5)
        .await
        .unwrap();
    for client in clients {
        client
            .wait_confirmed(&support.hash, Duration::from_secs(30))
            .await
            .unwrap();
    }
    wait_phase(clients, &id.to_string(), "Exploration").await;
    let vote =
        build_governance_vote_tx(&address, id, GovernanceVote::Yea, Timestamp::now()).unwrap();
    let voted = clients[0]
        .submit_signed(keys, &Transaction::GovernanceVote(vote), TxHash::ZERO)
        .await
        .unwrap();
    for client in clients {
        client
            .wait_confirmed(&voted.hash, Duration::from_secs(30))
            .await
            .unwrap();
    }
    wait_phase(clients, &id.to_string(), "Activated").await;
    for client in clients {
        let params = client.rpc_call("protocol_params", json!({})).await.unwrap();
        let row = params["governable_parameters"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["name"] == param.name())
            .unwrap();
        assert_eq!(row["current"], value.to_string());
    }
    id.to_string()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn signed_governance_reaches_activation_and_replays_on_a_fresh_node() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(std::env::var("RUST_LOG").unwrap_or_else(|_| "warn".into()))
        .with_test_writer()
        .try_init();
    let dir = tempfile::tempdir().unwrap();
    let mut nodes = Vec::new();
    let mut clients = Vec::new();
    let mut configs = Vec::new();
    let first_port = available_port();
    for i in 0..3 {
        let mut config = NodeConfig {
            network: NetworkId::Dev,
            data_dir: dir.path().join(format!("node{i}")),
            port: if i == 0 { first_port } else { available_port() },
            rpc_port: available_port(),
            enable_upnp: false,
            enable_faucet: false,
            bootstrap_peers: if i == 0 {
                vec![]
            } else {
                vec![format!("127.0.0.1:{first_port}")]
            },
            ..NodeConfig::default()
        };
        config.params.governance_proposal_duration_secs = 15;
        config.params.governance_exploration_duration_secs = 30;
        config.params.governance_cooldown_duration_secs = 5;
        config.params.governance_propagation_buffer_secs = 2;
        config.params.governance_proposal_endorsements = 1;
        config.params.governance_proposal_cost = 5;
        config.params.min_work_difficulty = 0;
        let node = RunningNode::launch(config.clone()).await;
        clients.push(node.client.clone());
        configs.push(config);
        nodes.push(node);
    }
    eprintln!("governance fixture: three nodes launched");
    wait_ready(&clients, &nodes).await;
    eprintln!("governance fixture: peers ready");
    let keys = burst_crypto::keypair_from_seed(&[0; 32]);
    let address = burst_crypto::derive_address(&keys.public);
    let head = clients[0].signing_state(&address).await.unwrap().head;
    if !cfg!(feature = "experimental-testnet") {
        let error = clients[0]
            .propose_parameter_signed(&keys, GovernableParam::BrnRate, 999)
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains(
                "governance requires certified activation; unavailable behind the release gate"
            ),
            "{error}"
        );
        assert_eq!(clients[0].signing_state(&address).await.unwrap().head, head);
        for node in &nodes {
            node.shutdown.shutdown();
        }
        for node in nodes {
            node.stop().await;
        }
        return;
    }
    let constitution = nodes[0]
        .store
        .meta_store()
        .get_meta("consti_engine")
        .unwrap();
    nodes[0]
        .store
        .meta_store()
        .delete_meta("consti_engine")
        .unwrap();
    let error = clients[0]
        .propose_parameter_signed(&keys, GovernableParam::BrnRate, 999)
        .await
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("missing persisted consti_engine"),
        "{error}"
    );
    assert_eq!(clients[0].signing_state(&address).await.unwrap().head, head);
    assert!(nodes[0]
        .store
        .meta_store()
        .get_meta("consti_engine")
        .is_err());
    // Restore only the exact saved bytes; admission must not invent replacement state.
    nodes[0]
        .store
        .meta_store()
        .put_meta("consti_engine", &constitution)
        .unwrap();
    eprintln!("governance fixture: missing-state rejection preserved account head");
    let id = change_rate(&clients, &keys, 123).await;
    eprintln!("all nodes activated the approved BRN rate");
    let expected: Value = clients[0]
        .rpc_call("governance_proposal_info", json!({"hash":id.to_string()}))
        .await
        .unwrap();
    for client in &clients {
        let params = client.rpc_call("protocol_params", json!({})).await.unwrap();
        assert_eq!(params["brn_rate"], "123");
        assert_eq!(client.signing_state(&address).await.unwrap().brn_spent, 5);
        let proposal = client
            .rpc_call("governance_proposal_info", json!({"hash":id.to_string()}))
            .await
            .unwrap();
        assert_eq!(proposal, expected);
    }
    let mut config = configs[0].clone();
    config.data_dir = dir.path().join("late");
    config.port = available_port();
    config.rpc_port = available_port();
    config.bootstrap_peers = vec![format!("127.0.0.1:{first_port}")];
    let late_client = NodeClient::new(format!("http://127.0.0.1:{}", config.rpc_port)).unwrap();
    let late = RunningNode::launch(config).await;
    wait_phase(
        std::slice::from_ref(&late_client),
        &id.to_string(),
        "Activated",
    )
    .await;
    assert_eq!(
        late_client
            .rpc_call("governance_proposal_info", json!({"hash":id.to_string()}))
            .await
            .unwrap(),
        expected
    );
    assert_eq!(
        late_client
            .rpc_call("protocol_params", json!({}))
            .await
            .unwrap()["brn_rate"],
        "123"
    );
    assert_eq!(
        late_client.signing_state(&address).await.unwrap().brn_spent,
        5
    );
    let mut all_clients = clients.clone();
    all_clients.push(late_client.clone());
    let zero = change_rate(&all_clients, &keys, 0).await;
    eprintln!("all nodes activated zero accrual; existing BRN can still fund governance");
    let restored = change_rate(&all_clients, &keys, 123).await;
    eprintln!("all nodes reversed zero accrual through a second paid proposal");
    for client in &all_clients {
        assert_eq!(client.signing_state(&address).await.unwrap().brn_spent, 15);
        for proposal in [&zero, &restored] {
            let info = client
                .rpc_call("governance_proposal_info", json!({"hash":proposal}))
                .await
                .unwrap();
            assert_eq!(info["phase"], "Activated");
        }
    }
    late.stop().await;
    for node in &nodes {
        node.shutdown.shutdown();
    }
    for node in nodes {
        node.stop().await;
    }
    let recovered = RunningNode::launch(configs[0].clone()).await;
    eprintln!("restarting the activated node from its persisted state");
    wait_phase(
        std::slice::from_ref(&clients[0]),
        &id.to_string(),
        "Activated",
    )
    .await;
    assert_eq!(
        clients[0]
            .rpc_call("governance_proposal_info", json!({"hash":id.to_string()}))
            .await
            .unwrap(),
        expected
    );
    assert_eq!(
        clients[0]
            .rpc_call("protocol_params", json!({}))
            .await
            .unwrap()["brn_rate"],
        "123"
    );
    assert_eq!(
        clients[0].signing_state(&address).await.unwrap().brn_spent,
        15
    );
    for proposal in [&zero, &restored] {
        let info = clients[0]
            .rpc_call("governance_proposal_info", json!({"hash":proposal}))
            .await
            .unwrap();
        assert_eq!(info["phase"], "Activated");
    }
    recovered.stop().await;
}

#[path = "../support/ports.rs"]
mod ports;
use ports::available_port;

#[cfg(feature = "experimental-testnet")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn creator_handover_and_governed_initial_grants_survive_restart() {
    let dir = tempfile::tempdir().unwrap();
    let creator = burst_crypto::keypair_from_seed(&[0; 32]);
    let creator_address = burst_crypto::derive_address(&creator.public);
    let first_port = available_port();
    let mut configs = Vec::new();
    let mut nodes = Vec::new();
    for index in 0..2 {
        let mut config = NodeConfig {
            network: NetworkId::Dev,
            data_dir: dir.path().join(format!("manual{index}")),
            port: if index == 0 {
                first_port
            } else {
                available_port()
            },
            rpc_port: available_port(),
            enable_upnp: false,
            creator_handover_required: true,
            bootstrap_peers: if index == 0 {
                vec![]
            } else {
                vec![format!("127.0.0.1:{first_port}")]
            },
            ..NodeConfig::default()
        };
        config.params.brn_rate = 0;
        config.params.bootstrap_exit_threshold = 2;
        config.params.endorsement_burn_amount = 1;
        config.params.min_work_difficulty = 0;
        config.params.governance_proposal_duration_secs = 5;
        config.params.governance_exploration_duration_secs = 10;
        config.params.governance_cooldown_duration_secs = 2;
        config.params.governance_propagation_buffer_secs = 1;
        config.params.governance_proposal_endorsements = 1;
        config.params.governance_quorum_bps = 1000;
        config.params.governance_proposal_cost = 5;
        nodes.push(RunningNode::launch_with_admin(config.clone()).await);
        configs.push(config);
    }
    let mut clients: Vec<_> = nodes.iter().map(|node| node.client.clone()).collect();
    wait_ready(&clients, &nodes).await;
    let components = clients[0]
        .rpc_call(
            "brn_components",
            json!({"account":creator_address.as_str()}),
        )
        .await
        .unwrap();
    assert_eq!(
        components["initial_verification_grant"],
        (100 * burst_types::BRN_UNIT).to_string()
    );
    let mut wallets = Vec::new();
    for (seed, grant) in [(41u8, 25 * burst_types::BRN_UNIT), (42u8, 0)] {
        change_parameter(
            &clients,
            &creator,
            GovernableParam::InitialVerifiedBrn,
            grant,
        )
        .await;
        let keys = burst_crypto::keypair_from_seed(&[seed; 32]);
        let address = burst_crypto::derive_address(&keys.public);
        let payment = clients[0].pay_signed(&creator, &address, 1).await.unwrap();
        clients[0]
            .wait_confirmed(&payment.hash, Duration::from_secs(30))
            .await
            .unwrap();
        let receipt = clients[0]
            .receive_signed(&keys, &payment.hash)
            .await
            .unwrap();
        clients[0]
            .wait_confirmed(&receipt.hash, Duration::from_secs(30))
            .await
            .unwrap();
        let delegation = burst_wallet_core::transaction_builder::build_change_rep_tx(
            &address,
            &creator_address,
            Timestamp::now(),
        )
        .unwrap();
        let delegated = clients[0]
            .submit_signed(
                &keys,
                &Transaction::ChangeRepresentative(delegation),
                TxHash::ZERO,
            )
            .await
            .unwrap();
        clients[0]
            .wait_confirmed(&delegated.hash, Duration::from_secs(30))
            .await
            .unwrap();
        let unverified = clients[0]
            .rpc_call("brn_components", json!({"account":address.as_str()}))
            .await
            .unwrap();
        assert_eq!(unverified["initial_verification_grant"], Value::Null);
        let endorsement = running_node::admin_rpc::endorse(&clients[0], address.as_str())
            .await
            .unwrap();
        for client in &clients {
            client
                .wait_confirmed(
                    endorsement["block_hash"].as_str().unwrap(),
                    Duration::from_secs(30),
                )
                .await
                .unwrap();
            let balance = client
                .rpc_call("brn_components", json!({"account":address.as_str()}))
                .await
                .unwrap();
            assert_eq!(balance["initial_verification_grant"], grant.to_string());
            assert_eq!(
                client
                    .rpc_call("account_balance", json!({"account":address.as_str()}))
                    .await
                    .unwrap()["brn_balance"],
                grant.to_string()
            );
            assert_eq!(
                client
                    .rpc_call("bootstrap_status", json!({}))
                    .await
                    .unwrap()["active"],
                true
            );
        }
        wallets.push((address, grant));
    }
    let (target, grant) = &wallets[0];
    let impostor = burst_crypto::keypair_from_seed(&[42; 32]);
    let denied = clients[0]
        .unverify_signed(&impostor, target)
        .await
        .unwrap_err();
    assert!(
        denied
            .to_string()
            .contains("creator unverification authority"),
        "{denied}"
    );
    assert!(clients[0]
        .unverify_signed(&creator, &creator_address)
        .await
        .is_err());
    let before = clients[0]
        .rpc_call("account_balance", json!({"account":target.as_str()}))
        .await
        .unwrap();
    let withdrawal_epoch =
        clients[0].rpc_call("params_hash", json!({})).await.unwrap()["payment_epoch"].clone();
    let withdrawn = clients[0].unverify_signed(&creator, target).await.unwrap();
    for client in &clients {
        client
            .wait_confirmed(&withdrawn.hash, Duration::from_secs(30))
            .await
            .unwrap();
        let components = client
            .rpc_call("brn_components", json!({"account":target.as_str()}))
            .await
            .unwrap();
        assert_eq!(components["accrual_active"], false);
        assert!(components["accrual_stopped_at"].is_u64());
        let after = client
            .rpc_call("account_balance", json!({"account":target.as_str()}))
            .await
            .unwrap();
        assert_eq!(after["brn_balance"], before["brn_balance"]);
        assert_eq!(after["trst_balance"], before["trst_balance"]);
        let info = client
            .rpc_call("account_info", json!({"account":target.as_str()}))
            .await
            .unwrap();
        assert_eq!(info["verification_state"], "deactivated");
    }
    assert!(clients[0].unverify_signed(&creator, target).await.is_err());
    for node in nodes.drain(..) {
        node.stop().await;
    }
    for config in &configs {
        nodes.push(RunningNode::launch_with_admin(config.clone()).await);
    }
    clients = nodes.iter().map(|node| node.client.clone()).collect();
    wait_ready(&clients, &nodes).await;
    for client in &clients {
        assert_eq!(
            client
                .rpc_call("brn_components", json!({"account":target.as_str()}))
                .await
                .unwrap()["accrual_active"],
            false
        );
    }
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let mut settled = true;
            for client in &clients {
                let params = client.rpc_call("params_hash", json!({})).await.unwrap();
                settled &= params["payment_epoch"] != withdrawal_epoch;
            }
            if settled {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("creator withdrawal did not reach a certified checkpoint");
    tokio::time::sleep(Duration::from_secs(1)).await;
    let renewed = running_node::admin_rpc::endorse(&clients[0], target.as_str())
        .await
        .unwrap();
    for client in &clients {
        client
            .wait_confirmed(
                renewed["block_hash"].as_str().unwrap(),
                Duration::from_secs(30),
            )
            .await
            .unwrap();
        let components = client
            .rpc_call("brn_components", json!({"account":target.as_str()}))
            .await
            .unwrap();
        assert_eq!(components["accrual_active"], true);
        assert_eq!(components["initial_verification_grant"], grant.to_string());
        assert_eq!(components["paused_intervals"].as_array().unwrap().len(), 1);
        assert_eq!(
            client
                .rpc_call("account_balance", json!({"account":target.as_str()}))
                .await
                .unwrap()["brn_balance"],
            grant.to_string()
        );
    }
    let handover = clients[0]
        .complete_bootstrap_signed(&creator)
        .await
        .unwrap();
    wait_phase(&clients, &handover.hash, "Activated").await;
    for client in &clients {
        let status = client
            .rpc_call("bootstrap_status", json!({}))
            .await
            .unwrap();
        assert_eq!(status["active"], false);
        assert_eq!(status["exit_policy"], "creator_signed");
        assert!(client.complete_bootstrap_signed(&creator).await.is_err());
        let denied = client
            .unverify_signed(&creator, &wallets[0].0)
            .await
            .unwrap_err();
        assert!(
            denied
                .to_string()
                .contains("creator unverification authority"),
            "{denied}"
        );
    }
    for node in nodes.drain(..) {
        node.stop().await;
    }
    for config in &configs {
        nodes.push(RunningNode::launch_with_admin(config.clone()).await);
    }
    clients = nodes.iter().map(|node| node.client.clone()).collect();
    wait_ready(&clients, &nodes).await;
    for client in &clients {
        assert_eq!(
            client
                .rpc_call("bootstrap_status", json!({}))
                .await
                .unwrap()["active"],
            false
        );
        for (address, grant) in &wallets {
            let state = client
                .rpc_call("brn_components", json!({"account":address.as_str()}))
                .await
                .unwrap();
            assert_eq!(state["initial_verification_grant"], grant.to_string());
        }
        let target =
            burst_crypto::derive_address(&burst_crypto::keypair_from_seed(&[43; 32]).public);
        assert!(running_node::admin_rpc::endorse(client, target.as_str())
            .await
            .is_err());
    }
    let target = burst_crypto::derive_address(&burst_crypto::keypair_from_seed(&[43; 32]).public);
    let ordinary = burst_wallet_core::transaction_builder::build_endorse_tx(
        &creator_address,
        &target,
        1,
        Timestamp::now(),
    )
    .unwrap();
    let submitted = clients[0]
        .submit_signed(&creator, &Transaction::Endorse(ordinary), TxHash::ZERO)
        .await
        .unwrap();
    for client in &clients {
        client
            .wait_confirmed(&submitted.hash, Duration::from_secs(30))
            .await
            .unwrap();
        let status = client
            .rpc_call("verification_status", json!({"account":target.as_str()}))
            .await
            .unwrap();
        assert_eq!(status["endorser_count"], 1);
    }
    for node in nodes {
        node.stop().await;
    }
}

#[cfg(feature = "experimental-testnet")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn account_key_rotation_preserves_wallet_and_replays_on_fresh_peer() {
    use burst_ledger::StateBlock;
    use burst_wallet_core::account_rotation;
    let _ = tracing_subscriber::fmt()
        .with_env_filter(std::env::var("RUST_LOG").unwrap_or_else(|_| "warn".into()))
        .with_test_writer()
        .try_init();
    let resume = std::env::var_os("BURST_ROTATION_RESUME_DIR");
    let dir = if let Some(path) = &resume {
        std::path::PathBuf::from(path)
    } else if let Some(base) = std::env::var_os("BURST_TEST_ARTIFACT_DIR") {
        std::fs::create_dir_all(&base).unwrap();
        tempfile::tempdir_in(base).unwrap().keep()
    } else {
        tempfile::tempdir().unwrap().keep()
    };
    eprintln!("retained rotation fixture: {}", dir.display());
    let creator = burst_crypto::keypair_from_seed(&[0; 32]);
    let creator_address = burst_crypto::derive_address(&creator.public);
    let old = burst_crypto::keypair_from_seed(&[51; 32]);
    let replacement = burst_crypto::keypair_from_seed(&[52; 32]);
    let account = burst_crypto::derive_address(&old.public);
    let first_port = available_port();
    let mut configs = Vec::new();
    let mut nodes = Vec::new();
    for index in 0..2 {
        let mut config = NodeConfig {
            network: NetworkId::Dev,
            data_dir: dir.as_path().join(format!("rotation{index}")),
            port: if index == 0 {
                first_port
            } else {
                available_port()
            },
            rpc_port: available_port(),
            enable_upnp: false,
            creator_handover_required: true,
            // Each representative identity has one durable signing journal.
            enable_representative: index == 0,
            bootstrap_peers: if index == 0 {
                vec![]
            } else {
                vec![format!("127.0.0.1:{first_port}")]
            },
            ..NodeConfig::default()
        };
        config.params.brn_rate = 0;
        config.params.min_work_difficulty = 0;
        config.params.governance_proposal_cost = 5;
        config.params.endorsement_burn_amount = 1;
        config.params.governance_proposal_duration_secs = 5;
        config.params.governance_exploration_duration_secs = 10;
        config.params.governance_cooldown_duration_secs = 2;
        config.params.governance_propagation_buffer_secs = 1;
        config.params.governance_proposal_endorsements = 1;
        config.params.governance_quorum_bps = 1000;
        assert!(config.params.initial_verified_brn > 10 + config.params.endorsement_burn_amount);
        nodes.push(RunningNode::launch_with_admin(config.clone()).await);
        configs.push(config);
    }
    let mut clients: Vec<_> = nodes.iter().map(|node| node.client.clone()).collect();
    wait_ready(&clients, &nodes).await;
    if resume.is_some() {
        let proposal = std::env::var("BURST_ROTATION_RESUME_PROPOSAL")
            .expect("retained-state diagnostic requires the existing proposal hash");
        use burst_store::{account::AccountStore, block::BlockStore};
        for info in nodes[0].store.account_store().all_accounts().unwrap() {
            for hash in nodes[0]
                .store
                .block_store()
                .get_account_blocks(&info.address)
                .unwrap()
            {
                let bytes = nodes[0].store.block_store().get_block(&hash).unwrap();
                let block: StateBlock = bincode::deserialize(&bytes).unwrap();
                eprintln!(
                    "retained block {} {:?} account={} at={} previous={} epoch={}",
                    block.hash,
                    block.block_type,
                    block.account,
                    block.timestamp.as_secs(),
                    block.previous,
                    block.payment_epoch
                );
            }
        }
        wait_phase(&clients, &proposal, "Activated").await;
        for node in nodes {
            node.stop().await;
        }
        return;
    }
    let sent = clients[0].pay_signed(&creator, &account, 10).await.unwrap();
    clients[0].receive_signed(&old, &sent.hash).await.unwrap();
    let delegate = burst_wallet_core::transaction_builder::build_change_rep_tx(
        &account,
        &creator_address,
        Timestamp::now(),
    )
    .unwrap();
    clients[0]
        .submit_signed(
            &old,
            &Transaction::ChangeRepresentative(delegate),
            TxHash::ZERO,
        )
        .await
        .unwrap();
    let verified = running_node::admin_rpc::endorse(&clients[0], account.as_str())
        .await
        .unwrap();
    for client in &clients {
        client
            .wait_confirmed(
                verified["block_hash"].as_str().unwrap(),
                Duration::from_secs(30),
            )
            .await
            .unwrap();
    }
    let before = clients[0]
        .rpc_call("brn_components", json!({"account":account.as_str()}))
        .await
        .unwrap();
    let state = clients[0].signing_state(&account).await.unwrap();
    let info = clients[0]
        .rpc_call(
            "block_info",
            json!({"hash":state.head.to_string(),"include_signed_block":true}),
        )
        .await
        .unwrap();
    let previous: StateBlock =
        serde_json::from_str(info["signed_block"].as_str().unwrap()).unwrap();
    let params = clients[0].rpc_call("params_hash", json!({})).await.unwrap();
    let draft = account_rotation::prepare(
        &previous,
        &replacement.public,
        state.payment_epoch,
        parse_hash(params["params_hash"].as_str().unwrap()).unwrap(),
        Timestamp::now(),
    )
    .unwrap();
    let approval = account_rotation::approve(&draft, &replacement).unwrap();
    let rotation = account_rotation::authorize(draft, &previous, &approval, &old).unwrap();
    let result = clients[0]
        .rpc_call(
            "process",
            json!({"block":serde_json::to_string(&rotation).unwrap()}),
        )
        .await
        .unwrap();
    assert_eq!(result["hash"], rotation.hash.to_string());
    for client in &clients {
        client
            .wait_confirmed(&rotation.hash.to_string(), Duration::from_secs(30))
            .await
            .unwrap();
        let after = client.signing_state(&account).await.unwrap();
        assert_eq!(after.trst_balance, state.trst_balance);
        assert_eq!(after.brn_spent, state.brn_spent);
        assert_eq!(after.representative, state.representative);
        let brn = client
            .rpc_call("brn_components", json!({"account":account.as_str()}))
            .await
            .unwrap();
        assert_eq!(
            brn["initial_verification_grant"],
            before["initial_verification_grant"]
        );
        assert_eq!(
            client
                .rpc_call("verification_status", json!({"account":account.as_str()}))
                .await
                .unwrap()["phase"],
            "verified"
        );
    }
    assert!(clients[0]
        .pay_signed(&old, &creator_address, 1)
        .await
        .is_err());
    let authority = rotation.successor_authority().unwrap();
    let independent = clients[0]
        .clone()
        .with_account_authority(account.clone(), authority.clone());
    let scope = burst_wallet_core::delegation::view::ScopeChoice::Parameter("brn_rate".into());
    let outgoing = burst_wallet_core::delegation::view::Query {
        account: account.to_string(),
        direction: burst_wallet_core::delegation::view::Direction::Outgoing,
        scope: Some(scope.clone()),
        cursor: None,
    };
    let page = independent.delegation_keys(&outgoing).await.unwrap();
    let delegated = independent
        .set_scoped_delegation(
            &replacement,
            &scope,
            Some(&creator_address),
            "0",
            &page.genesis,
        )
        .await
        .unwrap();
    independent
        .wait_confirmed(&delegated.hash, Duration::from_secs(30))
        .await
        .unwrap();
    let entry = independent.delegation_keys(&outgoing).await.unwrap();
    assert_eq!(entry.entries[0].owner, account.as_str());
    assert_eq!(
        entry.entries[0]
            .grant
            .as_ref()
            .unwrap()
            .authority_binding()
            .unwrap()
            .unwrap()
            .public_key,
        replacement.public
    );
    let revoked = independent
        .set_scoped_delegation(&replacement, &scope, None, "1", &page.genesis)
        .await
        .unwrap();
    independent
        .wait_confirmed(&revoked.hash, Duration::from_secs(30))
        .await
        .unwrap();
    assert!(independent
        .delegation_keys(&outgoing)
        .await
        .unwrap()
        .entries[0]
        .grant
        .is_none());
    let incoming = clients[0]
        .set_scoped_delegation(&creator, &scope, Some(&account), "0", &page.genesis)
        .await
        .unwrap();
    clients[0]
        .wait_confirmed(&incoming.hash, Duration::from_secs(30))
        .await
        .unwrap();
    let inbox = independent
        .delegation_keys(&burst_wallet_core::delegation::view::Query {
            account: account.to_string(),
            direction: burst_wallet_core::delegation::view::Direction::Incoming,
            scope: None,
            cursor: None,
        })
        .await
        .unwrap();
    let grant = inbox.entries[0].grant.as_ref().unwrap();
    assert_eq!(grant.recipient().unwrap(), account);
    grant.decrypt(&replacement.private).unwrap();
    assert!(grant.decrypt(&old.private).is_err());
    let revoked = clients[0]
        .set_scoped_delegation(&creator, &scope, None, "1", &page.genesis)
        .await
        .unwrap();
    clients[0]
        .wait_confirmed(&revoked.hash, Duration::from_secs(30))
        .await
        .unwrap();
    let minted = independent
        .pay_signed(&replacement, &account, 2)
        .await
        .unwrap();
    independent
        .receive_signed(&replacement, &minted.hash)
        .await
        .unwrap();
    let portfolio = independent
        .rpc_call("trst_portfolio", json!({"account":account.as_str()}))
        .await
        .unwrap();
    assert_eq!(portfolio["total_active"], "12");
    let batches = portfolio["batches"].as_array().unwrap();
    assert_eq!(batches.len(), 2);
    let ids = batches
        .iter()
        .map(|row| {
            parse_hash(row["id"].as_str().unwrap())
                .unwrap()
                .into_tx_hash()
        })
        .collect();
    let merge =
        burst_wallet_core::transaction_builder::build_merge_tx(&account, ids, Timestamp::now())
            .unwrap();
    let merged = independent
        .submit_signed(&replacement, &Transaction::Merge(merge), TxHash::ZERO)
        .await
        .unwrap();
    let provenance = clients[0]
        .rpc_call("trst_origins", json!({"origin":merged.hash}))
        .await
        .unwrap();
    assert_eq!(provenance["complete"], true);
    let origins = provenance["origins"].as_array().unwrap();
    assert_eq!(origins.len(), 2);
    assert!(origins
        .iter()
        .any(|row| row["originator"] == account.as_str()));
    assert!(origins
        .iter()
        .any(|row| row["originator"] == creator_address.as_str()));
    assert_eq!(
        independent
            .signing_state(&account)
            .await
            .unwrap()
            .trst_balance,
        12
    );
    let transfer = independent
        .transfer_signed(
            &replacement,
            &creator_address,
            1,
            parse_hash(&merged.hash).unwrap().into_tx_hash(),
        )
        .await
        .unwrap();
    clients[0]
        .receive_signed(&creator, &transfer.hash)
        .await
        .unwrap();
    assert_eq!(
        independent
            .signing_state(&account)
            .await
            .unwrap()
            .trst_balance,
        11
    );
    let voting_clients: Vec<_> = clients
        .iter()
        .cloned()
        .map(|client| client.with_account_authority(account.clone(), authority.clone()))
        .collect();
    change_parameter_for(
        &voting_clients,
        &replacement,
        &account,
        GovernableParam::BrnRate,
        1,
    )
    .await;
    let proposal = independent
        .propose_parameter_signed(&replacement, GovernableParam::BrnRate, 2)
        .await
        .unwrap();
    independent
        .withdraw_proposal_signed(
            &replacement,
            parse_hash(&proposal.hash).unwrap().into_tx_hash(),
        )
        .await
        .unwrap();
    let head = independent.signing_state(&account).await.unwrap().head;
    for node in nodes.drain(..) {
        node.stop().await;
    }
    for config in &configs {
        nodes.push(RunningNode::launch_with_admin(config.clone()).await);
    }
    clients = nodes.iter().map(|node| node.client.clone()).collect();
    wait_ready(&clients, &nodes).await;
    for client in &clients {
        assert_eq!(client.signing_state(&account).await.unwrap().head, head);
    }
    assert!(clients[0]
        .pay_signed(&old, &creator_address, 1)
        .await
        .is_err());
    let mut fresh = configs[1].clone();
    fresh.data_dir = dir.as_path().join("fresh");
    fresh.port = available_port();
    fresh.rpc_port = available_port();
    let fresh = RunningNode::launch_with_admin(fresh).await;
    fresh
        .client
        .wait_confirmed(&head.to_string(), Duration::from_secs(30))
        .await
        .unwrap();
    assert_eq!(
        fresh.client.signing_state(&account).await.unwrap().head,
        head
    );
    let recovered = fresh
        .client
        .rpc_call("trst_origins", json!({"origin":merged.hash}))
        .await
        .unwrap();
    assert_eq!(recovered["origins"], provenance["origins"]);
    assert_eq!(
        fresh
            .client
            .signing_state(&account)
            .await
            .unwrap()
            .trst_balance,
        11
    );
    fresh.stop().await;
    let independent = clients[0]
        .clone()
        .with_account_authority(account.clone(), authority.clone());
    independent
        .pay_signed(&replacement, &creator_address, 1)
        .await
        .unwrap();
    let epoch = independent
        .signing_state(&account)
        .await
        .unwrap()
        .payment_epoch;
    std::fs::write(
        dir.join("snapshot-input.json"),
        serde_json::to_vec(&json!({
            "config":configs[0],"account":account,"authority":authority,
            "rotation":rotation.hash,"epoch":epoch,
        }))
        .unwrap(),
    )
    .unwrap();
    for node in nodes {
        node.stop().await;
    }
}

#[test]
fn account_key_rotation_is_admitted_on_live() {
    use burst_wallet_core::account_rotation;
    let old = burst_crypto::keypair_from_seed(&[61; 32]);
    let new = burst_crypto::keypair_from_seed(&[62; 32]);
    let previous = burst_ledger::legacy_genesis_fixture(&burst_ledger::GenesisConfig {
        network: NetworkId::Live,
        creator: burst_crypto::derive_address(&old.public),
    });
    let epoch = burst_types::BlockHash::new([7; 32]);
    let draft = account_rotation::prepare(
        &previous,
        &new.public,
        epoch,
        burst_types::BlockHash::new([8; 32]),
        Timestamp::now(),
    )
    .unwrap();
    let proof = account_rotation::approve(&draft, &new).unwrap();
    let signed = account_rotation::authorize(draft, &previous, &proof, &old).unwrap();
    signed.validate_format().unwrap();
    // BlockProcessor::new uses Live. Supply the authenticated predecessor frontier;
    // this assertion covers admission, not durable economic confirmation.
    let mut processor = burst_node::block_processor::BlockProcessor::new(0, epoch);
    let mut frontier = burst_ledger::DagFrontier::new();
    frontier.update(previous.account.clone(), previous.hash);
    assert_eq!(
        processor.process(&signed, &mut frontier),
        burst_node::block_processor::ProcessResult::Accepted
    );
    assert_eq!(frontier.get_head(&signed.account), Some(&signed.hash));
    assert_eq!(processor.unchecked_count(), 0);
}

#[cfg(feature = "experimental-testnet")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "Requires BURST_ROTATION_SNAPSHOT_INPUT from the retained rotation journey"]
async fn account_authority_survives_authenticated_snapshot_installation() {
    use burst_node::confirmed_replay::snapshot::{
        archive::AuthenticatedSnapshot, export::SnapshotExport,
    };
    use burst_store::block::BlockStore;
    let _ = tracing_subscriber::fmt()
        .with_env_filter("burst_node=info,burst_network=warn")
        .with_test_writer()
        .try_init();
    async fn rpc_ready(node: RunningNode, stage: &str) -> RunningNode {
        eprintln!(
            "snapshot stage={stage} data={}",
            node.store.env().path().display()
        );
        tokio::time::timeout(Duration::from_secs(30), async move {
            loop {
                if node.is_finished() {
                    node.stop().await;
                    panic!("node exited at {stage}");
                }
                if node
                    .client
                    .rpc_call("bootstrap_status", json!({}))
                    .await
                    .is_ok()
                {
                    return node;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("RPC readiness timed out at {stage}"))
    }
    let input = std::env::var("BURST_ROTATION_SNAPSHOT_INPUT")
        .expect("reuse the completed rotation journey snapshot input");
    let saved: Value = serde_json::from_slice(&std::fs::read(&input).unwrap()).unwrap();
    let config: NodeConfig = serde_json::from_value(saved["config"].clone()).unwrap();
    let account: burst_types::WalletAddress =
        serde_json::from_value(saved["account"].clone()).unwrap();
    let authority: burst_ledger::account_authority::AccountAuthority =
        serde_json::from_value(saved["authority"].clone()).unwrap();
    let epoch: burst_types::BlockHash = serde_json::from_value(saved["epoch"].clone()).unwrap();
    let rotation: burst_types::BlockHash =
        serde_json::from_value(saved["rotation"].clone()).unwrap();
    let (export, store) = SnapshotExport::from_config(&config, epoch).unwrap();
    let creator = burst_crypto::keypair_from_seed(&[0; 32]);
    let attestation = export.attest(&store, &creator.private).unwrap();
    let root = std::path::Path::new(&input).parent().unwrap();
    let archive = root.join("account-authority.snapshot");
    let mut bytes = Vec::new();
    export.write(&[attestation], &mut bytes).unwrap();
    std::fs::write(&archive, &bytes).unwrap();
    let base = burst_node::checkpoint_replay::ReplayedCheckpoint::genesis_anchor(
        config.network,
        export.genesis_params(),
    )
    .unwrap();
    let authenticated = AuthenticatedSnapshot::read(&base, &mut bytes.as_slice()).unwrap();
    let state = authenticated.into_state();
    let expected = state.account(&account).unwrap().clone();
    assert!(expected.state.is_verified());
    let genesis_params = export.genesis_params().clone();
    drop(export);
    drop(store);
    let mut snapshot_config = config.clone();
    snapshot_config.params = genesis_params;
    snapshot_config.data_dir = tempfile::tempdir_in(root).unwrap().keep();
    snapshot_config.port = available_port();
    snapshot_config.rpc_port = available_port();
    snapshot_config.enable_representative = false;
    snapshot_config.snapshot_bootstrap = Some(archive);
    snapshot_config.bootstrap_peers = vec![format!("127.0.0.1:{}", config.port)];
    let source = rpc_ready(RunningNode::launch_with_admin(config).await, "source").await;
    let snapshot_node = rpc_ready(
        RunningNode::launch_with_admin(snapshot_config.clone()).await,
        "snapshot-install",
    )
    .await;
    assert_eq!(
        snapshot_node
            .client
            .confirmed_account_authority(&account)
            .await
            .unwrap(),
        authority
    );
    let recovered = snapshot_node.client.signing_state(&account).await.unwrap();
    snapshot_node
        .client
        .wait_confirmed(&expected.head.to_string(), Duration::from_secs(30))
        .await
        .unwrap();
    assert_eq!(recovered.trst_balance, expected.trst_balance);
    assert!(
        !snapshot_node.store.block_store().exists(&rotation).unwrap(),
        "rotation body should not be needed to retain active authority"
    );
    snapshot_node.stop().await;
    snapshot_config.snapshot_bootstrap = None;
    let snapshot_node = rpc_ready(
        RunningNode::launch_with_admin(snapshot_config).await,
        "snapshot-restart",
    )
    .await;
    let latest = source.client.signing_state(&account).await.unwrap().head;
    snapshot_node
        .client
        .wait_confirmed(&latest.to_string(), Duration::from_secs(30))
        .await
        .unwrap();
    let replacement = burst_crypto::keypair_from_seed(&[52; 32]);
    let old = burst_crypto::keypair_from_seed(&[51; 32]);
    assert!(snapshot_node
        .client
        .pay_signed(&old, &burst_crypto::derive_address(&creator.public), 1)
        .await
        .is_err());
    let client = snapshot_node
        .client
        .clone()
        .with_account_authority(account.clone(), authority);
    let payment = client
        .pay_signed(
            &replacement,
            &burst_crypto::derive_address(&creator.public),
            1,
        )
        .await
        .unwrap();
    client
        .wait_confirmed(&payment.hash, Duration::from_secs(30))
        .await
        .unwrap();
    assert_eq!(
        source.client.signing_state(&account).await.unwrap().head,
        parse_hash(&payment.hash).unwrap()
    );
    snapshot_node.stop().await;
    source.stop().await;
}
