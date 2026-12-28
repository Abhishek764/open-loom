# Person segmentation model

`selfie_segmentation_landscape.onnx` is Google's MediaPipe Selfie Segmentation (landscape) model (Apache License 2.0),
converted to ONNX by the `onnx-community` project:
<https://huggingface.co/onnx-community/mediapipe_selfie_segmentation_landscape>

Input `pixel_values`: 1×3×144×256 RGB, 0..1. Output `alphas`: how likely each pixel is a person.

The test picture `../tests/astronaut.png` is a NASA portrait of Eileen Collins (public domain).
