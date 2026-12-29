//! The part of NVIDIA's encoder interface this project uses.
//!
//! Transcribed from `nvEncodeAPI.h` 12.0, which NVIDIA publishes under the MIT license:
//!
//! Copyright (c) 2010-2022 NVIDIA Corporation
//!
//! Permission is hereby granted, free of charge, to any person obtaining a copy of this
//! software and associated documentation files (the "Software"), to deal in the Software
//! without restriction, including without limitation the rights to use, copy, modify, merge,
//! publish, distribute, sublicense, and/or sell copies of the software, and to permit persons
//! to whom the software is furnished to do so, subject to the following conditions:
//!
//! The above copyright notice and this permission notice shall be included in all copies or
//! substantial portions of the Software.
//!
//! THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED,
//! INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR
//! PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE
//! FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR
//! OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
//! DEALINGS IN THE SOFTWARE.
//!
//! Version 12.0 on purpose: newer interfaces refuse to start on older drivers.

#![allow(non_snake_case)]

use std::ffi::{c_char, c_void};
use windows::core::GUID;

pub const API_VERSION: u32 = 12;

const fn version(v: u32) -> u32 {
    API_VERSION | (v << 16) | (0x7 << 28)
}
const fn version_ext(v: u32) -> u32 {
    version(v) | (1 << 31)
}

pub const CAPS_PARAM_VER: u32 = version(1);
pub const CREATE_BITSTREAM_BUFFER_VER: u32 = version(1);
pub const CONFIG_VER: u32 = version_ext(8);
pub const INITIALIZE_PARAMS_VER: u32 = version_ext(5);
pub const PRESET_CONFIG_VER: u32 = version_ext(4);
pub const PIC_PARAMS_VER: u32 = version_ext(6);
pub const LOCK_BITSTREAM_VER: u32 = version(2);
pub const MAP_INPUT_RESOURCE_VER: u32 = version(4);
pub const REGISTER_RESOURCE_VER: u32 = version(4);
pub const EVENT_PARAMS_VER: u32 = version(1);
pub const OPEN_SESSION_VER: u32 = version(1);
pub const FUNCTION_LIST_VER: u32 = version(2);

pub const CODEC_H264: GUID = GUID::from_u128(0x6bc82762_4e63_4ca4_aa85_1e50f321f6bf);
pub const PROFILE_H264_HIGH: GUID = GUID::from_u128(0xe7cbc309_4f7a_4b89_af2a_d537c92be310);
pub const PRESETS: [GUID; 7] = [
    GUID::from_u128(0xfc0a8d3e_45f8_4cf8_80c7_298871590ebf),
    GUID::from_u128(0xf581cfb8_88d6_4381_93f0_df13f9c27dab),
    GUID::from_u128(0x36850110_3a07_441f_94d5_3670631f91f6),
    GUID::from_u128(0x90a7b826_df06_4862_b9d2_cd6d73a08681),
    GUID::from_u128(0x21c6e6b4_297a_4cba_998f_b6cbde72ade3),
    GUID::from_u128(0x8e75c279_6299_4ab6_8302_0b215a335cf5),
    GUID::from_u128(0x84848c12_6f71_4c13_931b_53e283f57974),
];

pub const DEVICE_TYPE_DIRECTX: u32 = 0;
pub const RESOURCE_TYPE_DIRECTX: u32 = 0;
pub const BUFFER_USAGE_INPUT_IMAGE: u32 = 0;
pub const FORMAT_NV12: u32 = 1;
pub const RC_VBR: u32 = 1;
pub const TUNING_HIGH_QUALITY: u32 = 1;
pub const PIC_STRUCT_FRAME: u32 = 1;
pub const PIC_TYPE_IDR: u32 = 3;

pub const CAPS_WIDTH_MAX: u32 = 16;
pub const CAPS_HEIGHT_MAX: u32 = 17;
pub const CAPS_ASYNC_ENCODE: u32 = 30;

// Bit positions inside `RcParams::flags`.
pub const RC_ENABLE_AQ: u32 = 1 << 3;
pub const RC_ENABLE_LOOKAHEAD: u32 = 1 << 5;
pub const RC_ENABLE_TEMPORAL_AQ: u32 = 1 << 8;
// Bit positions inside `ConfigH264::flags`.
pub const H264_REPEAT_SPS_PPS: u32 = 1 << 12;
// Bit positions inside `InitializeParams::flags`.
pub const INIT_ENABLE_WEIGHTED_PREDICTION: u32 = 1 << 4;

#[repr(C)]
pub struct CapsParam {
    pub version: u32,
    pub capsToQuery: u32,
    pub reserved: [u32; 62],
}

#[repr(C)]
pub struct CreateBitstreamBuffer {
    pub version: u32,
    pub size: u32,
    pub memoryHeap: u32,
    pub reserved: u32,
    pub bitstreamBuffer: *mut c_void,
    pub bitstreamBufferPtr: *mut c_void,
    pub reserved1: [u32; 58],
    pub reserved2: [*mut c_void; 64],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Qp {
    pub interP: u32,
    pub interB: u32,
    pub intra: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RcParams {
    pub version: u32,
    pub rateControlMode: u32,
    pub constQP: Qp,
    pub averageBitRate: u32,
    pub maxBitRate: u32,
    pub vbvBufferSize: u32,
    pub vbvInitialDelay: u32,
    pub flags: u32,
    pub minQP: Qp,
    pub maxQP: Qp,
    pub initialRCQP: Qp,
    pub temporallayerIdxMask: u32,
    pub temporalLayerQP: [u8; 8],
    pub targetQuality: u8,
    pub targetQualityLSB: u8,
    pub lookaheadDepth: u16,
    pub lowDelayKeyFrameScale: u8,
    pub yDcQPIndexOffset: i8,
    pub uDcQPIndexOffset: i8,
    pub vDcQPIndexOffset: i8,
    pub qpMapMode: u32,
    pub multiPass: u32,
    pub alphaLayerBitrateRatio: u32,
    pub cbQPIndexOffset: i8,
    pub crQPIndexOffset: i8,
    pub reserved2: u16,
    pub reserved: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VuiParameters {
    pub overscanInfoPresentFlag: u32,
    pub overscanInfo: u32,
    pub videoSignalTypePresentFlag: u32,
    pub videoFormat: u32,
    pub videoFullRangeFlag: u32,
    pub colourDescriptionPresentFlag: u32,
    pub colourPrimaries: u32,
    pub transferCharacteristics: u32,
    pub colourMatrix: u32,
    pub chromaSampleLocationFlag: u32,
    pub chromaSampleLocationTop: u32,
    pub chromaSampleLocationBot: u32,
    pub bitstreamRestrictionFlag: u32,
    pub timingInfoPresentFlag: u32,
    pub numUnitInTicks: u32,
    pub timeScale: u32,
    pub reserved: [u32; 12],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ConfigH264 {
    pub flags: u32,
    pub level: u32,
    pub idrPeriod: u32,
    pub separateColourPlaneFlag: u32,
    pub disableDeblockingFilterIDC: u32,
    pub numTemporalLayers: u32,
    pub spsId: u32,
    pub ppsId: u32,
    pub adaptiveTransformMode: u32,
    pub fmoMode: u32,
    pub bdirectMode: u32,
    pub entropyCodingMode: u32,
    pub stereoMode: u32,
    pub intraRefreshPeriod: u32,
    pub intraRefreshCnt: u32,
    pub maxNumRefFrames: u32,
    pub sliceMode: u32,
    pub sliceModeData: u32,
    pub h264VUIParameters: VuiParameters,
    pub ltrNumFrames: u32,
    pub ltrTrustMode: u32,
    pub chromaFormatIDC: u32,
    pub maxTemporalLayers: u32,
    pub useBFramesAsRef: u32,
    pub numRefL0: u32,
    pub numRefL1: u32,
    pub reserved1: [u32; 267],
    pub reserved2: [*mut c_void; 64],
}

/// The header's codec union. `ConfigH264` is its largest member.
#[repr(C)]
#[derive(Clone, Copy)]
pub union CodecConfig {
    pub h264: ConfigH264,
    pub reserved: [u32; 320],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Config {
    pub version: u32,
    pub profileGUID: GUID,
    pub gopLength: u32,
    pub frameIntervalP: i32,
    pub monoChromeEncoding: u32,
    pub frameFieldMode: u32,
    pub mvPrecision: u32,
    pub rcParams: RcParams,
    pub codec: CodecConfig,
    pub reserved: [u32; 278],
    pub reserved2: [*mut c_void; 64],
}

#[repr(C)]
pub struct PresetConfig {
    pub version: u32,
    pub presetCfg: Config,
    pub reserved1: [u32; 255],
    pub reserved2: [*mut c_void; 64],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MeHintCounts {
    pub bits: u32,
    pub reserved1: [u32; 3],
}

#[repr(C)]
pub struct InitializeParams {
    pub version: u32,
    pub encodeGUID: GUID,
    pub presetGUID: GUID,
    pub encodeWidth: u32,
    pub encodeHeight: u32,
    pub darWidth: u32,
    pub darHeight: u32,
    pub frameRateNum: u32,
    pub frameRateDen: u32,
    pub enableEncodeAsync: u32,
    pub enablePTD: u32,
    pub flags: u32,
    pub privDataSize: u32,
    pub privData: *mut c_void,
    pub encodeConfig: *mut Config,
    pub maxEncodeWidth: u32,
    pub maxEncodeHeight: u32,
    pub maxMEHintCountsPerBlock: [MeHintCounts; 2],
    pub tuningInfo: u32,
    pub bufferFormat: u32,
    pub reserved: [u32; 287],
    pub reserved2: [*mut c_void; 64],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TimeCode {
    pub displayPicStruct: u32,
    pub clockTimestamp: [[u32; 2]; 3],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PicParamsH264 {
    pub displayPOCSyntax: u32,
    pub reserved3: u32,
    pub refPicFlag: u32,
    pub colourPlaneId: u32,
    pub forceIntraRefreshWithFrameCnt: u32,
    pub flags: u32,
    pub sliceTypeData: *mut u8,
    pub sliceTypeArrayCnt: u32,
    pub seiPayloadArrayCnt: u32,
    pub seiPayloadArray: *mut c_void,
    pub sliceMode: u32,
    pub sliceModeData: u32,
    pub ltrMarkFrameIdx: u32,
    pub ltrUseFrameBitmap: u32,
    pub ltrUsageMode: u32,
    pub forceIntraSliceCount: u32,
    pub forceIntraSliceIdx: *mut u32,
    pub h264ExtPicParams: [u32; 32],
    pub timeCode: TimeCode,
    pub reserved: [u32; 203],
    pub reserved2: [*mut c_void; 61],
}

/// The header's per-picture union. Another codec's member is larger than the H.264 one,
/// so the padding sets the size.
#[repr(C)]
#[derive(Clone, Copy)]
pub union CodecPicParams {
    pub h264: PicParamsH264,
    pub reserved: [u64; 194],
}

#[repr(C)]
pub struct PicParams {
    pub version: u32,
    pub inputWidth: u32,
    pub inputHeight: u32,
    pub inputPitch: u32,
    pub encodePicFlags: u32,
    pub frameIdx: u32,
    pub inputTimeStamp: u64,
    pub inputDuration: u64,
    pub inputBuffer: *mut c_void,
    pub outputBitstream: *mut c_void,
    pub completionEvent: *mut c_void,
    pub bufferFmt: u32,
    pub pictureStruct: u32,
    pub pictureType: u32,
    pub codecPicParams: CodecPicParams,
    pub meHintCountsPerBlock: [MeHintCounts; 2],
    pub meExternalHints: *mut c_void,
    pub reserved1: [u32; 6],
    pub reserved2: [*mut c_void; 2],
    pub qpDeltaMap: *mut i8,
    pub qpDeltaMapSize: u32,
    pub reservedBitFields: u32,
    pub meHintRefPicDist: [u16; 2],
    pub alphaBuffer: *mut c_void,
    pub meExternalSbHints: *mut c_void,
    pub meSbHintsCount: u32,
    pub reserved3: [u32; 285],
    pub reserved4: [*mut c_void; 58],
}

#[repr(C)]
pub struct LockBitstream {
    pub version: u32,
    pub flags: u32,
    pub outputBitstream: *mut c_void,
    pub sliceOffsets: *mut u32,
    pub frameIdx: u32,
    pub hwEncodeStatus: u32,
    pub numSlices: u32,
    pub bitstreamSizeInBytes: u32,
    pub outputTimeStamp: u64,
    pub outputDuration: u64,
    pub bitstreamBufferPtr: *mut c_void,
    pub pictureType: u32,
    pub pictureStruct: u32,
    pub frameAvgQP: u32,
    pub frameSatd: u32,
    pub ltrFrameIdx: u32,
    pub ltrFrameBitmap: u32,
    pub temporalId: u32,
    pub reserved: [u32; 12],
    pub intraMBCount: u32,
    pub interMBCount: u32,
    pub averageMVX: i32,
    pub averageMVY: i32,
    pub alphaLayerSizeInBytes: u32,
    pub reserved1: [u32; 218],
    pub reserved2: [*mut c_void; 64],
}

#[repr(C)]
pub struct MapInputResource {
    pub version: u32,
    pub subResourceIndex: u32,
    pub inputResource: *mut c_void,
    pub registeredResource: *mut c_void,
    pub mappedResource: *mut c_void,
    pub mappedBufferFmt: u32,
    pub reserved1: [u32; 251],
    pub reserved2: [*mut c_void; 63],
}

#[repr(C)]
pub struct RegisterResource {
    pub version: u32,
    pub resourceType: u32,
    pub width: u32,
    pub height: u32,
    pub pitch: u32,
    pub subResourceIndex: u32,
    pub resourceToRegister: *mut c_void,
    pub registeredResource: *mut c_void,
    pub bufferFormat: u32,
    pub bufferUsage: u32,
    pub pInputFencePoint: *mut c_void,
    pub reserved1: [u32; 247],
    pub reserved2: [*mut c_void; 61],
}

#[repr(C)]
pub struct EventParams {
    pub version: u32,
    pub reserved: u32,
    pub completionEvent: *mut c_void,
    pub reserved1: [u32; 253],
    pub reserved2: [*mut c_void; 64],
}

#[repr(C)]
pub struct OpenSessionParams {
    pub version: u32,
    pub deviceType: u32,
    pub device: *mut c_void,
    pub reserved: *mut c_void,
    pub apiVersion: u32,
    pub reserved1: [u32; 253],
    pub reserved2: [*mut c_void; 64],
}

type Unused = *mut c_void;
type Session = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct FunctionList {
    pub version: u32,
    pub reserved: u32,
    pub open_encode_session: Unused,
    pub get_encode_guid_count: Unused,
    pub get_encode_profile_guid_count: Unused,
    pub get_encode_profile_guids: Unused,
    pub get_encode_guids: Unused,
    pub get_input_format_count: Unused,
    pub get_input_formats: Unused,
    pub get_encode_caps:
        Option<unsafe extern "system" fn(Session, GUID, *mut CapsParam, *mut i32) -> i32>,
    pub get_encode_preset_count: Unused,
    pub get_encode_preset_guids: Unused,
    pub get_encode_preset_config: Unused,
    pub initialize_encoder:
        Option<unsafe extern "system" fn(Session, *mut InitializeParams) -> i32>,
    pub create_input_buffer: Unused,
    pub destroy_input_buffer: Unused,
    pub create_bitstream_buffer:
        Option<unsafe extern "system" fn(Session, *mut CreateBitstreamBuffer) -> i32>,
    pub destroy_bitstream_buffer: Option<unsafe extern "system" fn(Session, *mut c_void) -> i32>,
    pub encode_picture: Option<unsafe extern "system" fn(Session, *mut PicParams) -> i32>,
    pub lock_bitstream: Option<unsafe extern "system" fn(Session, *mut LockBitstream) -> i32>,
    pub unlock_bitstream: Option<unsafe extern "system" fn(Session, *mut c_void) -> i32>,
    pub lock_input_buffer: Unused,
    pub unlock_input_buffer: Unused,
    pub get_encode_stats: Unused,
    pub get_sequence_params: Unused,
    pub register_async_event: Option<unsafe extern "system" fn(Session, *mut EventParams) -> i32>,
    pub unregister_async_event: Option<unsafe extern "system" fn(Session, *mut EventParams) -> i32>,
    pub map_input_resource:
        Option<unsafe extern "system" fn(Session, *mut MapInputResource) -> i32>,
    pub unmap_input_resource: Option<unsafe extern "system" fn(Session, *mut c_void) -> i32>,
    pub destroy_encoder: Option<unsafe extern "system" fn(Session) -> i32>,
    pub invalidate_ref_frames: Unused,
    pub open_encode_session_ex:
        Option<unsafe extern "system" fn(*mut OpenSessionParams, *mut Session) -> i32>,
    pub register_resource: Option<unsafe extern "system" fn(Session, *mut RegisterResource) -> i32>,
    pub unregister_resource: Option<unsafe extern "system" fn(Session, *mut c_void) -> i32>,
    pub reconfigure_encoder: Unused,
    pub reserved1: Unused,
    pub create_mv_buffer: Unused,
    pub destroy_mv_buffer: Unused,
    pub run_motion_estimation_only: Unused,
    pub get_last_error_string: Option<unsafe extern "system" fn(Session) -> *const c_char>,
    pub set_io_cuda_streams: Unused,
    pub get_encode_preset_config_ex:
        Option<unsafe extern "system" fn(Session, GUID, GUID, u32, *mut PresetConfig) -> i32>,
    pub get_sequence_param_ex: Unused,
    pub reserved2: [Unused; 277],
}

pub type CreateInstance = unsafe extern "system" fn(*mut FunctionList) -> i32;
pub type GetMaxVersion = unsafe extern "system" fn(*mut u32) -> i32;

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    /// Sizes and offsets printed by MSVC for the original header.
    #[test]
    fn layout_matches_the_header() {
        assert_eq!(size_of::<CapsParam>(), 256);
        assert_eq!(size_of::<CreateBitstreamBuffer>(), 776);
        assert_eq!(size_of::<RcParams>(), 128);
        assert_eq!(size_of::<VuiParameters>(), 112);
        assert_eq!(size_of::<ConfigH264>(), 1792);
        assert_eq!(size_of::<CodecConfig>(), 1792);
        assert_eq!(size_of::<Config>(), 3584);
        assert_eq!(size_of::<PresetConfig>(), 5128);
        assert_eq!(size_of::<InitializeParams>(), 1808);
        assert_eq!(size_of::<PicParamsH264>(), 1536);
        assert_eq!(size_of::<CodecPicParams>(), 1552);
        assert_eq!(size_of::<PicParams>(), 3360);
        assert_eq!(size_of::<LockBitstream>(), 1544);
        assert_eq!(size_of::<MapInputResource>(), 1544);
        assert_eq!(size_of::<RegisterResource>(), 1536);
        assert_eq!(size_of::<EventParams>(), 1544);
        assert_eq!(size_of::<OpenSessionParams>(), 1552);
        assert_eq!(size_of::<FunctionList>(), 2552);

        assert_eq!(offset_of!(Config, rcParams), 40);
        assert_eq!(offset_of!(Config, codec), 168);
        assert_eq!(offset_of!(RcParams, flags), 36);
        assert_eq!(offset_of!(RcParams, multiPass), 100);
        assert_eq!(offset_of!(ConfigH264, h264VUIParameters), 72);
        assert_eq!(offset_of!(ConfigH264, useBFramesAsRef), 200);
        assert_eq!(offset_of!(InitializeParams, encodeConfig), 88);
        assert_eq!(offset_of!(InitializeParams, tuningInfo), 136);
        assert_eq!(offset_of!(PicParams, inputBuffer), 40);
        assert_eq!(offset_of!(PicParams, codecPicParams), 80);
        assert_eq!(offset_of!(PicParams, qpDeltaMap), 1712);
        assert_eq!(offset_of!(LockBitstream, bitstreamBufferPtr), 56);
        assert_eq!(offset_of!(LockBitstream, alphaLayerSizeInBytes), 156);
        assert_eq!(offset_of!(RegisterResource, bufferUsage), 44);
        assert_eq!(offset_of!(MapInputResource, mappedResource), 24);
        assert_eq!(offset_of!(FunctionList, register_resource), 248);
        assert_eq!(offset_of!(FunctionList, get_encode_preset_config_ex), 320);
    }

    #[test]
    fn versions_match_the_header() {
        assert_eq!(CONFIG_VER, 0xf008_000c);
        assert_eq!(INITIALIZE_PARAMS_VER, 0xf005_000c);
        assert_eq!(PIC_PARAMS_VER, 0xf006_000c);
        assert_eq!(FUNCTION_LIST_VER, 0x7002_000c);
        assert_eq!(RC_ENABLE_AQ, 0x8);
        assert_eq!(RC_ENABLE_LOOKAHEAD, 0x20);
        assert_eq!(RC_ENABLE_TEMPORAL_AQ, 0x100);
        assert_eq!(H264_REPEAT_SPS_PPS, 0x1000);
    }
}
