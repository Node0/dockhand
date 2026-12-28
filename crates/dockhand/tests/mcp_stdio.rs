//! MCP over real stdio, against the built executable: initialization,
//! tools/list, valid previews, stale requests, invalid options, and rejected
//! write requests. Stdout must contain only protocol messages.
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

struct Client {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
}

impl Client {
    fn start(args: &[&str]) -> Client {
        let mut child = Command::new(env!("CARGO_BIN_EXE_dockhand"))
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start dockhand mcp");
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let mut client = Client { child, stdin, stdout, next_id: 1 };
        let init = client.request(
            "initialize",
            json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "0"}}),
        );
        assert!(init["result"]["capabilities"]["tools"].is_object(), "{init}");
        client.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        client
    }

    fn send(&mut self, message: &Value) {
        writeln!(self.stdin, "{message}").unwrap();
        self.stdin.flush().unwrap();
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        let mut line = String::new();
        self.stdout.read_line(&mut line).unwrap();
        // Every line on stdout is a protocol message.
        let message: Value =
            serde_json::from_str(&line).unwrap_or_else(|e| panic!("stdout is not JSON-RPC ({e}): {line}"));
        assert_eq!(message["jsonrpc"], "2.0");
        assert_eq!(message["id"], id);
        message
    }

    /// Calls a tool and parses the JSON text it returns.
    fn tool(&mut self, name: &str, arguments: Value) -> Value {
        let reply = self.request("tools/call", json!({"name": name, "arguments": arguments}));
        let text = reply["result"]["content"][0]["text"].as_str().unwrap_or_else(|| panic!("no text in {reply}"));
        serde_json::from_str(text).unwrap_or_else(|e| panic!("tool text is not JSON ({e}): {text}"))
    }

    fn finish(mut self) -> String {
        drop(self.stdin);
        let status = self.child.wait().unwrap();
        assert!(status.success());
        let mut rest = String::new();
        std::io::Read::read_to_string(&mut self.stdout, &mut rest).unwrap();
        assert!(rest.trim().is_empty(), "unexpected extra stdout: {rest}");
        let mut stderr = String::new();
        std::io::Read::read_to_string(self.child.stderr.as_mut().unwrap(), &mut stderr).unwrap();
        stderr
    }
}

#[test]
fn tools_list_exposes_only_inspect_and_propose() {
    let mut client = Client::start(&["mcp", "--demo"]);
    let list = client.request("tools/list", json!({}));
    let mut names: Vec<&str> =
        list["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "catalog_list",
            "inventory_list",
            "layout_compare",
            "md_list",
            "operation_status",
            "plan_preview",
            "provider_status",
            "storage_inspect",
            "zfs_list"
        ]
    );
    // Closed objects: unknown properties are refused by the schema.
    for tool in list["result"]["tools"].as_array().unwrap() {
        let schema = &tool["inputSchema"];
        if schema["properties"].as_object().is_some_and(|p| !p.is_empty()) {
            assert_eq!(schema["additionalProperties"], false, "{}", tool["name"]);
        }
    }
    // A write request is rejected: there is no such tool.
    for name in ["apply", "plan_apply", "run_command", "md_create"] {
        let reply = client.request("tools/call", json!({"name": name, "arguments": {}}));
        assert!(reply["error"].is_object() || reply["result"]["isError"] == true, "{name}: {reply}");
    }
    client.finish();
}

// The example payload of spec section 10, in the prepared fixture.
#[test]
fn plan_preview_example_from_the_spec() {
    let mut client = Client::start(&["mcp", "--demo"]);
    let list = client.tool("inventory_list", json!({"kind": "partition"}));
    assert_eq!(list["generation"], 42);
    let payload = json!({"generation":42,"intent":{"kind":"md_create","name":"cache","level":"raid0","members":["part-a","part-b","part-c"],"chunk_bytes":524288,"metadata":"1.2"}});
    let ready = client.tool("plan_preview", payload);
    assert_eq!(ready["outcome"], "ready");
    assert_eq!(ready["ordered_slots"], json!(["part-a", "part-b", "part-c"]));
    assert_eq!(ready["full_stripe_bytes"], 1_572_864);
    assert_eq!(ready["tolerated_failures"], 0);
    assert_eq!(ready["write_authority"], false);
    let plan = ready["rendered_plan"].as_str().unwrap();
    assert!(plan.contains("mdadm --create /dev/md/cache --level=0 --raid-devices=3 --chunk=512"));
    assert!(!plan.contains("sudo"));

    // A stale generation is refused.
    let stale = client.tool("plan_preview", json!({"generation":41,"intent":{"kind":"md_create","name":"cache","level":"raid0","members":["part-a","part-b","part-c"]}}));
    assert_eq!(stale["outcome"], "blocked");
    assert_eq!(stale["diagnostics"][0]["code"], "STALE_INVENTORY");
    // A path is not an inventory identity.
    let path = client.tool("plan_preview", json!({"generation":42,"intent":{"kind":"md_create","name":"cache","level":"raid0","members":["/dev/nvme0n1p1","part-b"]}}));
    assert_eq!(path["outcome"], "blocked");
    assert!(path["diagnostics"][0]["cause"].as_str().unwrap().contains("not an ID in this inventory"));
    // An invalid option is refused by the closed schema, before any planning.
    let bad = client.request("tools/call", json!({"name": "plan_preview", "arguments": {"generation":42,"intent":{"kind":"md_create","name":"cache","level":"raid0","members":["part-a"],"force":true}}}));
    assert!(bad["error"].is_object() || bad["result"]["isError"] == true, "{bad}");
    let stderr = client.finish();
    assert!(!stderr.contains("panicked"), "{stderr}");
}

#[test]
fn blank_disks_and_missing_mdadm_answer_with_remedies() {
    // With blank disks: needs, with a GoTo remedy for Partition.
    let mut client = Client::start(&["mcp", "--demo", "--stage", "blank"]);
    let disks = client.tool("inventory_list", json!({"kind": "disk", "limit": 3}));
    let ids: Vec<Value> = disks["items"].as_array().unwrap().iter().map(|d| d["id"].clone()).collect();
    assert_eq!(ids, [json!("disk-a"), json!("disk-b"), json!("disk-c")]);
    assert_eq!(disks["next_cursor"], 3);
    let needs = client.tool(
        "plan_preview",
        json!({"generation":41,"intent":{"kind":"md_create","name":"cache","level":"raid0","members":ids}}),
    );
    assert_eq!(needs["outcome"], "needs");
    assert_eq!(needs["remedies"][0]["remedy"], "go_to");
    assert_eq!(needs["remedies"][0]["manager"], "partition");
    assert_eq!(needs["remedies"][0]["predicate"], "verified_linux_raid_partitions");
    // Layouts for three disks, with both survival numbers.
    let layouts = client.tool("layout_compare", json!({"generation":41,"disk_ids":["disk-a","disk-b","disk-c"]}));
    let raid5 = layouts["md"].as_array().unwrap().iter().find(|r| r["layout"] == "RAID 5").unwrap();
    assert_eq!((raid5["survives_for_certain"].as_u64(), raid5["survives_best_case"].as_u64()), (Some(1), Some(1)));
    let raid6 = layouts["md"].as_array().unwrap().iter().find(|r| r["layout"] == "RAID 6").unwrap();
    assert_eq!(raid6["reason"], "RAID 6 needs 4 disks, 3 checked");
    client.finish();

    // With mdadm missing: needs, with a RunCommand remedy and its grade. No sudo in argv.
    let mut client = Client::start(&["mcp", "--demo", "--stage", "mdadm_missing"]);
    let needs = client.tool("plan_preview", json!({"generation":41,"intent":{"kind":"md_create","name":"cache","level":"raid0","members":["disk-a","disk-b","disk-c"]}}));
    assert_eq!(needs["remedies"][0]["remedy"], "run_command");
    assert_eq!(needs["remedies"][0]["argv"], json!(["apt", "install", "mdadm"]));
    assert_eq!(needs["remedies"][0]["grade"], "simulated");
    let status = client.tool("provider_status", json!({}));
    assert!(
        status["providers"][1]["state"].get("tool_missing").is_some()
            || status["providers"][0]["state"].get("tool_missing").is_some()
    );
    client.finish();
}

#[test]
fn proxmox_answers_name_storage_and_guest_numbers_only() {
    let mut client = Client::start(&["mcp", "--demo", "--stage", "pve_storage_registered"]);
    let pools = client.tool("zfs_list", json!({}));
    let tank = pools["pools"].as_array().unwrap().iter().find(|p| p["name"] == "tank").unwrap().clone();
    // GUIDs travel as strings, above 2^63 intact (T-43).
    let guid = tank["guid"].as_str().expect("the GUID is a string");
    assert!(guid.parse::<u64>().unwrap() > 1 << 63);
    assert_eq!(tank["proxmox_storage"][0]["name"], "tank-guests");
    assert_eq!(tank["proxmox_guests"][0]["vmid"], 102);
    let blocked = client.tool("plan_preview", json!({"generation":60,"intent":{"kind":"zpool_export","pool":guid}}));
    assert_eq!(blocked["outcome"], "blocked");
    let codes: Vec<&str> =
        blocked["diagnostics"].as_array().unwrap().iter().map(|d| d["code"].as_str().unwrap()).collect();
    assert!(codes.contains(&"PVE_STORAGE_ACTIVE") && codes.contains(&"VOLUME_OPEN"), "{codes:?}");
    client.finish();
}

#[test]
fn live_mcp_is_read_only_and_keeps_serials_out() {
    let mut client = Client::start(&["mcp"]);
    let list = client.tool("inventory_list", json!({}));
    let text = list.to_string();
    for item in list["items"].as_array().unwrap() {
        let id = item["id"].as_str().unwrap();
        assert!(id.len() <= 24, "IDs are opaque and short: {id}");
    }
    // The live identity is built from WWN and serial; neither may appear.
    let inventory = dockhand_runtime::LiveScan::inventory(1).expect("live scan works unprivileged");
    for disk in &inventory.disks {
        assert!(disk.serial.is_empty() || !text.contains(&disk.serial), "a serial leaked into MCP");
        assert!(!text.contains(&disk.id.0), "a raw identity leaked into MCP");
    }
    for path in ["/dev/disk/by-id", "/dev/nvme", "/dev/sd"] {
        assert!(!text.contains(path), "host paths stay out of MCP summaries: {path}");
    }
    let catalog = client.tool("catalog_list", json!({"hazard": "salvage"}));
    assert!(catalog["operations"].as_array().unwrap().iter().all(|op| op["live_here"] == false));
    client.finish();
}
