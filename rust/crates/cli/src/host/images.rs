use super::*;

impl Book<'_> {
    pub(super) fn image_derivatives(
        &mut self,
        helper: &Helper,
        preparation: &mut ProjectionPreparation,
        remaining: &mut u64,
    ) -> Result<BTreeMap<u64, String>> {
        let mut derivatives = BTreeMap::new();

        let requests = std::mem::take(&mut preparation.image_requests);
        if requests.len() as u64 > helper.budget.max_files.get() {
            return Err("Image conversion file budget exceeded".into());
        }
        for mut request in requests {
            let recoverable = request.recipe == ImageConversionRecipe::PsdToPngV1
                || request.color_transform.is_some();
            let image_wasm_path = helper
                .image_wasm_path
                .as_deref()
                .ok_or("Prepared image requires --image-wasm")?;
            if request.source_byte_length.get() > helper.budget.max_input_bytes.get() {
                self.engine.refuse_image_derivative(
                    preparation.id,
                    ImageDerivativeRefusal {
                        preparation: preparation.id,
                        generation: preparation.generation,
                        model_hash: preparation.model_hash.clone(),
                        profile_hash: preparation.profile_hash.clone(),
                        index: request.index,
                        source_sha256: request.source_sha256,
                        reason: ImageDerivativeRefusalReason::Budget,
                    },
                )?;
                continue;
            }
            if let MediaOrigin::Manifest(id) = &request.origin {
                let original = self
                    .assembly
                    .resource(id, request.source_byte_length.get())?;
                if original.len() as u64 != request.source_byte_length.get()
                    || hash(&original) != request.source_sha256
                {
                    return Err("Image source differs from preparation".into());
                }
                request.source_data = Some(STANDARD.encode(original));
            }
            let data = protocol::ImageData {
                id: preparation.id,
                generation: preparation.generation,
                model_hash: &preparation.model_hash,
                profile_hash: &preparation.profile_hash,
                request: &request,
                image_wasm_path,
                max_output_bytes: *remaining,
            };
            let reply: protocol::ImageReply = helper.call(
                protocol::Kind::Image,
                &data,
                self.limits.max_artifact_bytes.get(),
            )?;
            let supplement = match reply {
                protocol::ImageReply::Derived { supplement } => supplement,
                protocol::ImageReply::Refused { refusal } => {
                    let eligible = recoverable
                        || refusal.reason == ImageDerivativeRefusalReason::Budget
                        || (refusal.reason == ImageDerivativeRefusalReason::Profile
                            && request.icc_sha256.is_some());
                    if refusal.index != request.index || !eligible {
                        return Err("Invalid image helper refusal".into());
                    }
                    self.engine
                        .refuse_image_derivative(preparation.id, refusal)?;
                    continue;
                }
            };
            if supplement.index != request.index
                || supplement.source_sha256 != request.source_sha256
                || supplement.png_base64.len() as u64 > 4 * remaining.div_ceil(3)
            {
                return Err("Invalid image helper output identity or size".into());
            }
            let png = supplement.png_base64.clone();
            let receipt = self
                .engine
                .supply_image_derivative(preparation.id, supplement)?;
            *remaining = remaining
                .checked_sub(receipt.value.output_byte_length.get())
                .ok_or("Derived media exceed writer budget")?;
            self.record(receipt);
            derivatives.insert(request.index.get(), png);
        }
        Ok(derivatives)
    }
}
