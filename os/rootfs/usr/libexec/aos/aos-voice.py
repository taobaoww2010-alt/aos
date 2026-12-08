#!/usr/bin/env python3
"""AOS 本地语音引擎

用法（由 /usr/libexec/aos/aos-voice 转发）：
    aos-voice.py speak      # stdin 读文本，合成并播放
    aos-voice.py listen [秒] # 录音 N 秒（默认 6），识别后把文本打到 stdout

模型放在 `$XDG_DATA_HOME/aos/voice/models`，onnx 推理由 sherpa-onnx 提供，
完全离线；识别结果只在最后一行输出，供界面直接取用。
"""

import glob
import os
import subprocess
import sys
import tempfile
import wave

STATE = os.path.join(
    os.environ.get("XDG_DATA_HOME") or os.path.expanduser("~/.local/share"),
    "aos",
    "voice",
)
MODELS = os.path.join(STATE, "models")


def pick(root, names):
    for name in names:
        path = os.path.join(root, name)
        if os.path.exists(path):
            return path
    return None


def onnx(root):
    files = sorted(glob.glob(os.path.join(root, "*.onnx")))
    return files[0] if files else None


def tts_dir():
    for entry in sorted(os.listdir(MODELS)):
        path = os.path.join(MODELS, entry)
        if os.path.isdir(path) and pick(path, ["tokens.txt"]) and onnx(path):
            return path
    return None


def asr_dir():
    for entry in sorted(os.listdir(MODELS)):
        path = os.path.join(MODELS, entry)
        if os.path.isdir(path) and "sense" in entry and pick(path, ["tokens.txt"]):
            return path
    return None


def speak(text):
    text = text.strip()
    if not text:
        return 0
    import numpy as np
    import sherpa_onnx

    root = tts_dir()
    if root is None:
        print("voice: tts model missing", file=sys.stderr)
        return 1
    model = onnx(root)
    tokens = pick(root, ["tokens.txt"])
    lexicon = pick(root, ["lexicon.txt"]) or ""
    dict_dir = os.path.join(root, "dict")
    if not os.path.isdir(dict_dir):
        dict_dir = ""
    rule_fsts = ",".join(
        path for path in (pick(root, ["phone.fst"]), pick(root, ["date.fst"]), pick(root, ["number.fst"])) if path
    )
    config = sherpa_onnx.OfflineTtsConfig(
        model=sherpa_onnx.OfflineTtsModelConfig(
            vits=sherpa_onnx.OfflineTtsVitsModelConfig(
                model=model,
                lexicon=lexicon,
                tokens=tokens,
                dict_dir=dict_dir,
            ),
            num_threads=2,
            debug=False,
            provider="cpu",
        ),
        rule_fsts=rule_fsts,
        max_num_sentences=2,
    )
    engine = sherpa_onnx.OfflineTts(config)
    audio = engine.generate(text[:420], sid=0, speed=1.02)
    samples = np.clip(np.array(audio.samples, dtype=np.float32), -1.0, 1.0)
    if samples.size == 0:
        return 1
    path = os.path.join(tempfile.gettempdir(), "aos-voice.wav")
    with wave.open(path, "wb") as handle:
        handle.setnchannels(1)
        handle.setsampwidth(2)
        handle.setframerate(audio.sample_rate)
        handle.writeframes((samples * 32767).astype(np.int16).tobytes())
    subprocess.run(["aplay", "-q", path], check=False)
    return 0


def listen(seconds):
    import numpy as np
    import sherpa_onnx

    root = asr_dir()
    if root is None:
        print("voice: asr model missing", file=sys.stderr)
        return 1
    model = pick(root, ["model.int8.onnx", "model.onnx"]) or onnx(root)
    tokens = pick(root, ["tokens.txt"])
    capture = subprocess.run(
        [
            "arecord",
            "-q",
            "-f",
            "S16_LE",
            "-r",
            "16000",
            "-c",
            "1",
            "-d",
            str(seconds),
            "-t",
            "raw",
        ],
        capture_output=True,
    )
    if not capture.stdout:
        print("voice: no audio", file=sys.stderr)
        return 1
    samples = np.frombuffer(capture.stdout, dtype=np.int16).astype(np.float32) / 32768.0
    # 静音时模型容易“脑补”出固定短语，先看能量，低于阈值直接返回空
    if samples.size == 0 or float(np.sqrt(np.mean(np.square(samples)))) < 0.010:
        print("")
        return 0
    try:
        recognizer = sherpa_onnx.OfflineRecognizer.from_sense_voice(
            model=model,
            tokens=tokens,
            num_threads=2,
            use_itn=True,
            language="auto",
            debug=False,
        )
    except TypeError:
        recognizer = sherpa_onnx.OfflineRecognizer.from_sense_voice(
            model=model,
            tokens=tokens,
            num_threads=2,
            use_itn=True,
            debug=False,
        )
    stream = recognizer.create_stream()
    stream.accept_waveform(16000, samples)
    recognizer.decode_stream(stream)
    text = stream.result.text.strip()
    # 少量固定幻觉短语、以及只剩一个字的噪声结果直接丢弃
    if text in ("The.", "The", "Thank you.", "谢谢观看", "谢谢大家", "[BLANK_AUDIO]"):
        text = ""
    if len("".join(ch for ch in text if ch.isalnum())) < 2:
        text = ""
    print(text)
    return 0


def main():
    command = sys.argv[1] if len(sys.argv) > 1 else "speak"
    if command == "speak":
        return speak(sys.stdin.read())
    if command == "listen":
        seconds = int(sys.argv[2]) if len(sys.argv) > 2 else 6
        return listen(max(1, min(seconds, 20)))
    print("usage: aos-voice.py speak|listen [seconds]", file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main())
