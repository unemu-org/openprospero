// SPDX-License-Identifier: BSD-2-Clause
//! Typed route decisions. Labels contain no guest values or source locations.

macro_rules! reasons {
    ($($variant:ident => $label:literal, $doc:literal;)*) => {
        /// Why a software/hybrid site did not use hardware sampling. Software
        /// reasons come from admission/snapshot decisions; hybrid reasons name
        /// semantics deliberately retained in the shader. First blocker wins.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum NativeReason { $(#[doc = $doc] $variant,)* }
        impl NativeReason {
            /// All reasons, in histogram order.
            pub const ALL: &'static [Self] = &[$(Self::$variant,)*];
            /// Stable label, also used by the runtime's existing fallback stats.
            pub fn label(self) -> &'static str { match self { $(Self::$variant => $label,)* } }
            /// Compile refusal of a host-decoded (BCn/packed) image without a
            /// native route, naming the planner's reason (S35 ln21: one
            /// undifferentiated message hid which feature was missing).
            pub fn host_refusal(self) -> &'static str {
                match self {
                    $(Self::$variant => concat!(
                        "host-decoded image (BCn/packed) has no native host route (",
                        $label,
                        "); no software decode"
                    ),)*
                }
            }
            /// Compile refusal of an array, cube, volume or BASE_LEVEL view
            /// without a hardware route, naming the planner's reason (S35 ln31:
            /// 546 refusals under one message hid that all were anisotropy or
            /// comparison).
            pub fn shaped_refusal(self) -> &'static str {
                match self {
                    $(Self::$variant => concat!(
                        "array, cube, volume or BASE_LEVEL view has no native hardware route (",
                        $label,
                        "); no software sampling"
                    ),)*
                }
            }
            /// Compile refusal of an anisotropic sample without a native
            /// route, naming the planner's reason (S35 ln25: the bare message
            /// did not say why the native route was missing).
            pub fn anisotropy_refusal(self) -> &'static str {
                match self {
                    $(Self::$variant => concat!(
                        "sampler anisotropy requires a supported native route (",
                        $label,
                        ")"
                    ),)*
                }
            }
        }
    }
}
reasons! {
    TextureMode => "texture_mode_software", "Software texture mode was explicitly selected.";
    HostUnavailable => "native_host_unavailable", "The ABI did not supply a native image route.";
    DescriptorUnresolved => "native_descriptor_unresolved", "The planning site has no resolved descriptor/instruction.";
    Opcode => "native_opcode", "The opcode has no native admission contract.";
    ImageType => "native_image_type", "The view is outside non-array 1D/2D.";
    Query => "native_load_query_compare", "LOD query retains the software computation (no texel reads).";
    Multilevel => "native_multilevel_lod", "Sampling can access mip levels absent from the host view.";
    SamplerFeature => "native_sampler", "The sampler cannot be decoded by the admitted native profile.";
    Anisotropy => "native_anisotropy_instruction_or_lod", "Anisotropy uses instruction/LOD features outside the native quality profile.";
    AddressMode => "native_address_mode", "GCN address preprocessing/wrapping stays in the shader.";
    MixedMinMag => "native_mixed_min_mag", "The exact GCN min/mag decision stays in the shader.";
    NumberFormat => "native_number_format", "Numeric conversion/filtering requires the exact shader profile.";
    IntegerFiltering => "native_integer_filter", "Linear integer filtering has no admitted semantics.";
    Comparison => "native_comparison", "Comparison happens per tap before exact PCF filtering.";
    Load => "native_load", "Integer-coordinate image loads use explicit shader bounds.";
    ExactFiltering => "native_exact_filtering", "GCN quantized weights, RTE/FTZ and endpoints stay in the shader.";
    VulkanFormat => "native_vulkan_format", "No native Vulkan storage representation exists.";
    DeviceCapability => "native_device_format", "The device rejects format, filtering or dimensions.";
    DescriptorLimit => "native_descriptor_limit", "The draw exceeded the native descriptor budget.";
    TextureExtent => "native_texture_extent", "The host texture extent cannot be represented.";
    TextureBudget => "native_texture_budget", "The native snapshot/expanded image exceeds its memory budget.";
    PartialMapping => "native_partial_mapping", "The entire native snapshot is not readable; per-sample guest access remains necessary.";
    BackingGeneration => "native_backing_generation", "Backing generation inspection failed.";
    ImportAlignment => "native_import_alignment", "The imported view cannot be addressed at the required alignment.";
    TilingLayout => "native_detile", "CPU detiling failed for the admitted layout.";
    TransferLayout => "native_transfer_layout", "The GPU conversion/detile plan cannot represent the layout.";
    FloatSpecial => "native_float_special", "Visible float NaN/infinity/denormal values require the software path.";
    Conversion => "native_conversion", "The snapshot's exact component conversion is unavailable.";
    HostFormatFeature => "native_host_format_feature", "A host-decoded (BCn/2_10_10_10) image uses a feature outside its hardware route.";
    HostFormat => "native_host_format", "The device lacks the native block-compressed/packed format (for BCn: textureCompressionBC).";
    ShapeFeature => "native_shape_feature", "An array, cube or volume view, or a nonzero BASE_LEVEL, uses a feature outside its hardware route.";
    GradientFeature => "native_gather_gradient_clamp", "The format/view has no matching gather, gradient or clamp route.";
}

/// Aggregate emitted route counts. No site identifiers or descriptor values.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ReasonCounts([usize; NativeReason::ALL.len()]);
impl Default for ReasonCounts {
    fn default() -> Self {
        Self([0; NativeReason::ALL.len()])
    }
}
impl ReasonCounts {
    /// Count one emitted descriptor-candidate route, including region copies.
    pub fn record(&mut self, reason: NativeReason) {
        self.0[reason as usize] += 1;
    }
    /// Number of emitted routes with this reason.
    pub fn count(&self, reason: NativeReason) -> usize {
        self.0[reason as usize]
    }
}
impl std::fmt::Debug for ReasonCounts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_map()
            .entries(NativeReason::ALL.iter().filter_map(|&r| {
                let count = self.count(r);
                (count != 0).then_some((r, count))
            }))
            .finish()
    }
}
