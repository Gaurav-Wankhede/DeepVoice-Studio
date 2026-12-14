pub mod dispatch;
pub mod schema;

#[cfg(test)]
mod tests {
    use super::{dispatch::apply_field_update, schema::build_studio_schema};
    use crate::dsp::chain::{DspParams, PresetId};

    #[test]
    fn schema_sliders_all_map_to_valid_dsp_params_fields() {
        let schema = build_studio_schema();
        assert_eq!(schema.version, "1.0");
        assert!(!schema.profiles.is_empty());
        assert!(!schema.ai_levels.is_empty());
        assert_eq!(schema.root.children.len(), schema.sliders.len());

        let base = DspParams::default();
        for slider in &schema.sliders {
            let mid = (slider.min + slider.max) * 0.5 / slider.scale;
            let updated = apply_field_update(base, slider.field, mid)
                .unwrap_or_else(|e| panic!("slider {} failed: {e}", slider.field));
            assert_eq!(updated.preset_id, PresetId::Custom);
            assert!(!updated.bypass);
        }
    }
}
