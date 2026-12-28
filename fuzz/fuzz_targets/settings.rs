#![no_main]

use libfuzzer_sys::fuzz_target;
use sisa_resilience_core::{Pipeline, PipelineSettings};

fuzz_target!(|bytes: &[u8]| {
    let Ok(settings) = serde_json::from_slice::<PipelineSettings>(bytes) else {
        return;
    };

    // Construction and validation must agree, including on the first invalid field.
    let built = Pipeline::new("settings", ())
        .unwrap()
        .with_settings(settings.clone());
    match settings.validate() {
        Err(error) => assert_eq!(built.unwrap_err().field(), error.field()),
        Ok(()) => {
            let pipeline = built.unwrap();
            let json = serde_json::to_vec(pipeline.settings()).unwrap();
            let decoded: PipelineSettings = serde_json::from_slice(&json).unwrap();
            assert_eq!(decoded, settings);
            assert!(decoded.validate().is_ok());
        }
    }
});
