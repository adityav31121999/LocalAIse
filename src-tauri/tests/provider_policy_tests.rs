//! Cross-module checks for the API inference boundary: endpoint policy,
//! provider descriptors, and backward-compatible provider config.

use localaise_lib::config::app_config::ApiProviderConfig;
use localaise_lib::harness::provider::list_providers;
use localaise_lib::network::policy;

#[test]
fn public_and_local_endpoints_are_allowed() {
    assert!(policy::check_inference_endpoint("https://api.openai.com/v1", false).is_ok());
    assert!(policy::check_inference_endpoint("https://openrouter.ai/api/v1", false).is_ok());
    assert!(policy::check_inference_endpoint("http://127.0.0.1:8080/v1", false).is_ok());
    assert!(policy::check_inference_endpoint("http://localhost:8080", false).is_ok());
}

#[test]
fn metadata_is_never_allowed_and_lan_needs_the_flag() {
    assert!(policy::check_inference_endpoint("http://169.254.169.254", true).is_err());
    assert!(policy::check_inference_endpoint("http://10.0.0.2:8080", false).is_err());
    assert!(policy::check_inference_endpoint("http://10.0.0.2:8080", true).is_ok());
    assert!(policy::check_inference_endpoint("https://user:pass@api.example.com", false).is_err());
}

#[test]
fn a_hostname_resolving_to_loopback_is_still_allowed() {
    // localhost is the one private destination an inference endpoint may use:
    // it is where a local OpenAI-compatible server runs.
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        assert!(policy::check_inference_endpoint_resolved("http://localhost:8080", false)
            .await
            .is_ok());
    });
}

#[test]
fn both_provider_adapters_are_listed() {
    let ids: Vec<String> = list_providers().into_iter().map(|provider| provider.id).collect();
    assert!(ids.contains(&"llama-server".to_string()));
    assert!(ids.contains(&"openai-compatible".to_string()));
}

#[test]
fn an_old_provider_config_loads_without_pricing() {
    // state.json written before pricing fields existed must still load.
    let config: ApiProviderConfig = serde_json::from_str(
        r#"{"id":"prov-1","label":"OpenAI","baseUrl":"https://api.openai.com/v1","model":"gpt-4.1-mini"}"#,
    )
    .unwrap();
    assert_eq!(config.input_cost_per_m, 0.0);
    assert_eq!(config.output_cost_per_m, 0.0);
    assert!(!config.allow_private_ip);
}
