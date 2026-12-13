//! Runs a compiled Core ML model (`.mlmodelc`) on macOS.
//!
//! This is one of the workspace's two exceptions to `forbid(unsafe_code)`: every
//! `objc2-core-ml` call is `unsafe`, so they live here, in one small module
//! with a SAFETY comment on each block, and callers get a safe API. The
//! exception is recorded in `engineering/decisions/audio-quality-analysis.md`
//! ("Core ML backend").
//!
//! The crate is empty on other platforms; depend on it under
//! `cfg(target_os = "macos")`.
#![cfg(target_os = "macos")]

use std::path::Path;
use std::sync::{Mutex, PoisonError};

use objc2::AllocAnyThread;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2_core_ml::{
    MLComputeUnits, MLDictionaryFeatureProvider, MLFeatureProvider, MLFeatureValue, MLModel,
    MLModelConfiguration, MLMultiArray, MLMultiArrayDataType,
};
use objc2_foundation::{NSArray, NSDictionary, NSError, NSNumber, NSString, NSURL};

/// A Core ML failure, with the framework's description.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("not a usable model path: {0}")]
    Path(String),
    #[error("Core ML couldn't load the model: {0}")]
    Load(String),
    #[error("Core ML prediction failed: {0}")]
    Predict(String),
    #[error("input holds {actual} values but its shape needs {expected}")]
    InputSize { expected: usize, actual: usize },
    #[error("the model has no multi-array output named {0}")]
    MissingOutput(String),
    #[error("Core ML laid the input out with strides {actual:?}, not the packed {expected:?}")]
    InputLayout {
        expected: Vec<usize>,
        actual: Vec<usize>,
    },
}

/// Which processors Core ML may schedule the model on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComputeUnits {
    CpuOnly,
    CpuAndGpu,
    CpuAndNeuralEngine,
    /// CPU, GPU, and Neural Engine: Core ML picks per layer.
    All,
}

impl ComputeUnits {
    fn raw(self) -> MLComputeUnits {
        match self {
            Self::CpuOnly => MLComputeUnits::CPUOnly,
            Self::CpuAndGpu => MLComputeUnits::CPUAndGPU,
            Self::CpuAndNeuralEngine => MLComputeUnits::CPUAndNeuralEngine,
            Self::All => MLComputeUnits::All,
        }
    }
}

/// An `MLModel` that may move between threads.
struct SendModel(Retained<MLModel>);

// SAFETY: Objective-C objects are reference counted atomically and may be
// used from any thread. Apple's headers don't promise that concurrent
// predictions on one MLModel are safe, so `Model` only reaches it through a
// Mutex and never shares it unlocked.
#[allow(unsafe_code)]
unsafe impl Send for SendModel {}

/// A loaded model. Predictions from several threads take turns.
pub struct Model {
    model: Mutex<SendModel>,
}

impl std::fmt::Debug for Model {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Model").finish_non_exhaustive()
    }
}

fn describe(error: &NSError) -> String {
    error.localizedDescription().to_string()
}

impl Model {
    /// Loads the compiled model directory at `path`.
    pub fn load(path: &Path, units: ComputeUnits) -> Result<Self, Error> {
        let url = NSURL::from_directory_path(path)
            .ok_or_else(|| Error::Path(path.display().to_string()))?;
        autoreleasepool(|_| {
            #[allow(unsafe_code)]
            // SAFETY: plain Objective-C calls on objects created here, with
            // arguments of the declared types. The model is retained by the
            // returned `Retained`.
            let model = unsafe {
                let config = MLModelConfiguration::new();
                config.setComputeUnits(units.raw());
                MLModel::modelWithContentsOfURL_configuration_error(&url, &config)
            }
            .map_err(|error| Error::Load(describe(&error)))?;
            Ok(Self {
                model: Mutex::new(SendModel(model)),
            })
        })
    }

    /// Runs one prediction with a single float32 input `name` of `shape`
    /// (row-major `data`) and returns each of `outputs` as float32 values in
    /// row-major order.
    pub fn predict(
        &self,
        name: &str,
        shape: &[usize],
        data: &[f32],
        outputs: &[&str],
    ) -> Result<Vec<Vec<f32>>, Error> {
        let expected = shape.iter().product::<usize>();
        if expected != data.len() {
            return Err(Error::InputSize {
                expected,
                actual: data.len(),
            });
        }
        // Core ML autoreleases intermediate objects; threads Rust spawns have
        // no pool of their own, so each prediction drains its own.
        autoreleasepool(|_| {
            let dims = shape
                .iter()
                .map(|&d| NSNumber::new_usize(d))
                .collect::<Vec<_>>();
            let dims = NSArray::from_retained_slice(&dims);
            // Row-major strides of a packed buffer, last dimension fastest.
            let mut packed = vec![1; shape.len()];
            for axis in (1..shape.len()).rev() {
                packed[axis - 1] = packed[axis] * shape[axis];
            }
            #[allow(unsafe_code)]
            // SAFETY: `initWithShape:dataType:error:` allocates a float32
            // buffer for `shape`, and the strides check below confirms it is
            // packed row-major, so it holds exactly `expected` scalars, which
            // `data.len()` equals (checked above): the copy stays in bounds.
            // The array is alive while its pointer is written.
            let array = unsafe {
                let array = MLMultiArray::initWithShape_dataType_error(
                    MLMultiArray::alloc(),
                    &dims,
                    MLMultiArrayDataType::Float32,
                )
                .map_err(|error| Error::Predict(describe(&error)))?;
                let strides = array
                    .strides()
                    .iter()
                    .map(|stride| stride.as_usize())
                    .collect::<Vec<_>>();
                if strides != packed {
                    return Err(Error::InputLayout {
                        expected: packed,
                        actual: strides,
                    });
                }
                #[allow(deprecated)]
                let pointer = array.dataPointer().cast::<f32>();
                std::ptr::copy_nonoverlapping(data.as_ptr(), pointer.as_ptr(), data.len());
                array
            };
            #[allow(unsafe_code)]
            // SAFETY: `featureValueWithMultiArray` takes any multi-array.
            let value = unsafe { MLFeatureValue::featureValueWithMultiArray(&array) };
            let key = NSString::from_str(name);
            let value: Retained<AnyObject> = value.into();
            let dictionary = NSDictionary::<NSString, AnyObject>::from_slices(&[&*key], &[&*value]);
            #[allow(unsafe_code)]
            // SAFETY: the dictionary maps NSString keys to MLFeatureValue
            // objects, the generic type `initWithDictionary:error:` expects.
            let provider = unsafe {
                MLDictionaryFeatureProvider::initWithDictionary_error(
                    MLDictionaryFeatureProvider::alloc(),
                    &dictionary,
                )
            }
            .map_err(|error| Error::Predict(describe(&error)))?;
            let provider = ProtocolObject::<dyn MLFeatureProvider>::from_ref(&*provider);

            let model = self.model.lock().unwrap_or_else(PoisonError::into_inner);
            #[allow(unsafe_code)]
            // SAFETY: the model is only used under the lock, and the provider
            // is a valid MLFeatureProvider for the call's duration.
            let result = unsafe { model.0.predictionFromFeatures_error(provider) }
                .map_err(|error| Error::Predict(describe(&error)))?;
            drop(model);

            outputs
                .iter()
                .map(|&output| {
                    let missing = || Error::MissingOutput(output.to_string());
                    #[allow(unsafe_code)]
                    // SAFETY: reads of a prediction result Core ML returned;
                    // indices stay below the array's own `count`.
                    unsafe {
                        let array = result
                            .featureValueForName(&NSString::from_str(output))
                            .and_then(|value| value.multiArrayValue())
                            .ok_or_else(missing)?;
                        let count = usize::try_from(array.count()).unwrap_or(0);
                        Ok((0..count)
                            .map(|index| {
                                array.objectAtIndexedSubscript(index.cast_signed()).as_f32()
                            })
                            .collect())
                    }
                })
                .collect()
        })
    }
}
