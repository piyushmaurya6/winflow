"""Zero-dependency real-time Google Gemini Live WebSocket dictation streamer."""

from __future__ import annotations

import base64
import hashlib
import json
import logging
import os
import queue
import re
import select
import socket
import ssl
import struct
import threading
import time
from typing import Callable

from .cleaner import contains_devanagari, transliterate_devanagari_to_hinglish
from .config import AppConfig
from .injector import is_modifier_held, type_text_at_cursor

log = logging.getLogger("winflow.live_gemini")

GEMINI_WS_HOST = "generativelanguage.googleapis.com"
GEMINI_WS_PATH = "/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent"

LIVE_MODEL_CANDIDATES: tuple[tuple[str, str], ...] = (
    ("models/gemini-3.5-transcribe-live", "transcribe"),
    ("models/gemini-transcribe-live-1", "transcribe"),
    ("models/gemini-2.5-flash-native-audio-latest", "native_audio"),
)

_MODEL_CACHE_LOCK = threading.Lock()
_LAST_WORKING_MODEL: dict[str, tuple[str, str]] = {}

_PURE_FILLERS = {
    "um",
    "umm",
    "ummm",
    "uh",
    "uhh",
    "uhhh",
    "erm",
    "er",
    "hmm",
    "hmmm",
    "ah",
    "ahh",
}
_EDGE_PUNCT_STRIP = ".,!?;:'\"()[]-—…।"
_CLOSING_PUNCT = set(".,!?;:)]}%”’")


def _build_live_system_instruction(cfg: AppConfig) -> str:
    parts: list[str] = []
    if cfg.language == "hinglish":
        parts.append(
            "Transcribe speech in natural Hinglish using ONLY standard English/Latin letters "
            "(like Apna, Bhai, Kaam, Jaldi). Never output Devanagari script."
        )
    elif cfg.language == "hi":
        parts.append("Transcribe speech accurately in Hindi (Devanagari script).")
    elif cfg.language == "en":
        parts.append("Transcribe speech accurately in English.")
    else:
        parts.append("Transcribe speech accurately in the spoken language.")

    terms = (cfg.custom_dictionary or "").strip()
    if terms:
        parts.append(f"Preferred spellings: {terms}.")
    return " ".join(parts)


class _Rfc6455TlsClient:
    """Single-owner, zero-dependency RFC 6455 TLS WebSocket client with persistent frame buffering."""

    def __init__(self, host: str, path: str, timeout: float = 8.0) -> None:
        raw = socket.create_connection((host, 443), timeout=timeout)
        ctx = ssl.create_default_context()
        self._sock = ctx.wrap_socket(raw, server_hostname=host)
        self._sock.settimeout(timeout)
        self._buf = bytearray()
        self._closed = False

        key = base64.b64encode(os.urandom(16)).decode("ascii")
        req = (
            f"GET {path} HTTP/1.1\r\n"
            f"Host: {host}\r\n"
            "Upgrade: websocket\r\n"
            "Connection: Upgrade\r\n"
            f"Sec-WebSocket-Key: {key}\r\n"
            "Sec-WebSocket-Version: 13\r\n\r\n"
        ).encode("ascii")
        self._sock.sendall(req)

        while b"\r\n\r\n" not in self._buf:
            chunk = self._sock.recv(4096)
            if not chunk:
                self.close()
                raise ConnectionError("WebSocket handshake EOF")
            self._buf.extend(chunk)

        sep_idx = self._buf.index(b"\r\n\r\n")
        header_bytes = bytes(self._buf[:sep_idx])
        del self._buf[: sep_idx + 4]

        status_line = header_bytes.split(b"\r\n", 1)[0].decode("ascii", "replace")
        if "101" not in status_line:
            self.close()
            raise ConnectionError(f"WebSocket handshake rejected: {status_line}")

        # Fixed read/write timeout set ONCE after handshake so OpenSSL state is never mutated mid-flight
        self._sock.settimeout(0.35)

    def has_readable_data(self, timeout: float = 0.02) -> bool:
        if self._closed:
            return False
        if len(self._buf) > 0:
            return True
        try:
            if self._sock.pending() > 0:
                return True
            r, _, _ = select.select([self._sock], [], [], timeout)
            return bool(r)
        except Exception:
            return False

    def _recv_exact(self, n: int, deadline: float | None = None) -> bytes:
        while len(self._buf) < n:
            if self._closed:
                raise ConnectionError("WebSocket closed")
            if deadline is not None and time.monotonic() >= deadline:
                raise socket.timeout("recv deadline exceeded")
            try:
                chunk = self._sock.recv(max(4096, n - len(self._buf)))
                if not chunk:
                    self._closed = True
                    raise ConnectionError("WebSocket EOF")
                self._buf.extend(chunk)
            except socket.timeout:
                if deadline is not None and time.monotonic() >= deadline:
                    raise
                if self._closed:
                    raise ConnectionError("WebSocket closed")
        out = bytes(self._buf[:n])
        del self._buf[:n]
        return out

    def _send_frame(self, opcode: int, data: bytes) -> None:
        if self._closed:
            raise ConnectionError("WebSocket closed")
        mask = os.urandom(4)
        header = bytearray([0x80 | opcode])
        n = len(data)
        if n < 126:
            header.append(0x80 | n)
        elif n < 65536:
            header.append(0x80 | 126)
            header.extend(struct.pack("!H", n))
        else:
            header.append(0x80 | 127)
            header.extend(struct.pack("!Q", n))
        header.extend(mask)
        masked = bytes(b ^ mask[i & 3] for i, b in enumerate(data))
        self._sock.sendall(bytes(header) + masked)

    def send_text(self, text: str) -> None:
        self._send_frame(0x1, text.encode("utf-8"))

    def recv_msg(self, timeout: float | None = None) -> tuple[str, str] | None:
        """Receive one complete WS message. Returns None if timeout expires before frame header."""
        deadline = (time.monotonic() + timeout) if timeout is not None else None
        try:
            b1, b2 = self._recv_exact(2, deadline=deadline)
        except socket.timeout:
            if len(self._buf) == 0:
                return None
            raise

        fragments: list[bytes] = []
        opcode_first: int | None = None

        while True:
            fin = bool(b1 & 0x80)
            op = b1 & 0x0F
            masked = bool(b2 & 0x80)
            length = b2 & 0x7F
            if length == 126:
                length = struct.unpack("!H", self._recv_exact(2))[0]
            elif length == 127:
                length = struct.unpack("!Q", self._recv_exact(8))[0]
            mask = self._recv_exact(4) if masked else None
            payload = self._recv_exact(length)
            if mask:
                payload = bytes(b ^ mask[i & 3] for i, b in enumerate(payload))

            if op == 0x8:  # CLOSE
                self._closed = True
                code = struct.unpack("!H", payload[:2])[0] if len(payload) >= 2 else 0
                reason = payload[2:].decode("utf-8", "replace") if len(payload) > 2 else ""
                return ("CLOSE", f"{code}:{reason}")
            if op == 0x9:  # PING
                try:
                    self._send_frame(0xA, payload)
                except Exception:
                    pass
                try:
                    b1, b2 = self._recv_exact(2, deadline=deadline)
                except socket.timeout:
                    if len(self._buf) == 0:
                        return None
                    raise
                continue
            if op == 0xA:  # PONG
                try:
                    b1, b2 = self._recv_exact(2, deadline=deadline)
                except socket.timeout:
                    if len(self._buf) == 0:
                        return None
                    raise
                continue

            if opcode_first is None:
                opcode_first = op
            fragments.append(payload)
            if fin:
                full = b"".join(fragments)
                return ("MSG", full.decode("utf-8", "replace"))
            b1, b2 = self._recv_exact(2)

    def close(self) -> None:
        if self._closed:
            return
        self._closed = True
        try:
            mask = os.urandom(4)
            payload = struct.pack("!H", 1000)
            header = bytes([0x88, 0x82]) + mask
            masked = bytes(b ^ mask[i & 3] for i, b in enumerate(payload))
            self._sock.sendall(header + masked)
        except Exception:
            pass
        try:
            self._sock.close()
        except Exception:
            pass


class LiveTranscriptAccumulator:
    """
    Zero-backspace word-level LocalAgreement-2 streaming accumulator.
    Prevents duplicate words across Gemini Live interim revisions and handles
    on-the-fly Hinglish Romanization, filler stripping, and spoken newline commands.
    """

    def __init__(
        self,
        language: str = "en",
        remove_fillers: bool = True,
        smart_formatting: bool = True,
        style_mode: str = "clean",
    ) -> None:
        self.language = language
        self.remove_fillers = remove_fillers
        self.smart_formatting = smart_formatting
        self.style_mode = style_mode

        self._prev_tokens: list[str] = []
        self._emitted_norm: list[str] = []
        self._full_parts: list[str] = []
        self._last_char: str = ""
        self._utterance_started: bool = False
        self._delta_buf: str = ""

    @property
    def full_text(self) -> str:
        return "".join(self._full_parts).strip()

    @staticmethod
    def _token_key(tok: str) -> str:
        return tok.strip(_EDGE_PUNCT_STRIP).lower()

    def _normalize_for_lang(self, text: str) -> str:
        out = (text or "").strip()
        if not out:
            return ""
        if self.language == "hinglish" and contains_devanagari(out):
            out = transliterate_devanagari_to_hinglish(out)
        # Normalize runs of spaces
        return re.sub(r"[ \t]+", " ", out).strip()

    def _format_new_tokens(self, tokens: list[str]) -> str:
        if not tokens:
            return ""

        raw_piece = " ".join(tokens)
        if self.smart_formatting and self.style_mode != "raw":
            raw_piece = re.sub(r"\s*\bnew paragraph\b\s*[.,]?\s*", "\n\n", raw_piece, flags=re.IGNORECASE)
            raw_piece = re.sub(r"\s*\bnew line\b\s*[.,]?\s*", "\n", raw_piece, flags=re.IGNORECASE)

        # Split preserving newline markers
        segments = re.split(r"(\n+)", raw_piece)
        out_chunks: list[str] = []
        for seg in segments:
            if not seg:
                continue
            if seg.startswith("\n"):
                # Strip trailing space before newline
                if out_chunks and out_chunks[-1].endswith(" "):
                    out_chunks[-1] = out_chunks[-1].rstrip(" ")
                out_chunks.append(seg)
                self._last_char = "\n"
                self._utterance_started = False
                continue

            words = seg.split()
            filtered: list[str] = []
            for w in words:
                key = self._token_key(w)
                if self.remove_fillers and self.style_mode != "raw" and key in _PURE_FILLERS:
                    continue
                filtered.append(w)
            if not filtered:
                continue

            # Capitalize first emitted word of an utterance if transliteration left it lowercase
            if not self._utterance_started and filtered[0] and filtered[0][0].islower():
                first = filtered[0]
                filtered[0] = first[0].upper() + first[1:]
            self._utterance_started = True

            piece = " ".join(filtered)
            if (
                self._last_char
                and not self._last_char.isspace()
                and piece[0] not in _CLOSING_PUNCT
            ):
                piece = " " + piece

            out_chunks.append(piece)
            self._last_char = piece[-1]

        emitted = "".join(out_chunks)
        if emitted:
            self._full_parts.append(emitted)
        return emitted

    def feed_interim(self, text: str) -> str:
        norm_text = self._normalize_for_lang(text)
        if not norm_text:
            return ""
        curr_tokens = norm_text.split()
        if not curr_tokens:
            return ""

        prev = self._prev_tokens
        agree_len = 0
        for a, b in zip(prev, curr_tokens):
            if self._token_key(a) == self._token_key(b) and self._token_key(a):
                agree_len += 1
            elif a.lower() == b.lower():
                agree_len += 1
            else:
                break

        prev_keys = [self._token_key(t) for t in prev]
        curr_keys = [self._token_key(t) for t in curr_tokens]
        if prev and curr_keys == prev_keys:
            # Stabilized across two consecutive interim updates
            confirmed_len = len(curr_tokens)
        else:
            # Hold back the newest unstable word unless prefix is shorter
            confirmed_len = min(agree_len, max(0, len(curr_tokens) - 1))

        self._prev_tokens = curr_tokens
        already = len(self._emitted_norm)
        if confirmed_len <= already:
            return ""

        new_tokens = curr_tokens[already:confirmed_len]
        self._emitted_norm.extend(self._token_key(t) for t in new_tokens)
        return self._format_new_tokens(new_tokens)

    def feed_final(self, text: str) -> str:
        norm_text = self._normalize_for_lang(text)
        if not norm_text:
            self._prev_tokens = []
            self._emitted_norm = []
            self._utterance_started = False
            return ""

        final_tokens = norm_text.split()
        final_keys = [self._token_key(t) for t in final_tokens]
        emitted_keys = self._emitted_norm

        matched = 0
        if emitted_keys:
            # Exact prefix match first
            for a, b in zip(emitted_keys, final_keys):
                if a == b:
                    matched += 1
                else:
                    break
            # Tolerate minor revision (e.g., word replaced or split) by checking tail anchor
            if matched < len(emitted_keys):
                # Search if the last emitted word appears near the emitted count
                last_em = emitted_keys[-1]
                search_start = max(0, len(emitted_keys) - 3)
                search_end = min(len(final_keys), len(emitted_keys) + 3)
                for idx in range(search_end - 1, search_start - 1, -1):
                    if final_keys[idx] == last_em:
                        matched = idx + 1
                        break
                else:
                    matched = min(len(final_keys), len(emitted_keys))

        tail_tokens = final_tokens[matched:]
        emitted = self._format_new_tokens(tail_tokens)

        # Reset per-utterance agreement window for next sentence in same session
        self._prev_tokens = []
        self._emitted_norm = []
        self._utterance_started = False
        return emitted

    def feed_delta(self, chunk: str) -> str:
        """Incremental delta handler for native-audio fallback models (e.g. gemini-2.5-flash-native-audio)."""
        if not chunk:
            return ""
        self._delta_buf += chunk
        # Emit complete words up to the last whitespace boundary
        match = re.search(r"^(.*\s)(\S*)$", self._delta_buf, flags=re.DOTALL)
        if not match:
            return ""
        ready, remainder = match.group(1), match.group(2)
        self._delta_buf = remainder
        norm = self._normalize_for_lang(ready)
        if not norm:
            return ""
        return self._format_new_tokens(norm.split())

    def flush_delta(self) -> str:
        if not self._delta_buf.strip():
            self._delta_buf = ""
            return ""
        norm = self._normalize_for_lang(self._delta_buf)
        self._delta_buf = ""
        if not norm:
            return ""
        return self._format_new_tokens(norm.split())


class GeminiLiveSession:
    """
    Streams 16 kHz mono PCM16 microphone audio over Google Gemini Live WebSocket API
    and types clean words directly at the cursor while the user is still speaking.
    """

    def __init__(
        self,
        api_key: str,
        cfg: AppConfig,
        on_typed: Callable[[str], None] | None = None,
        on_status: Callable[[str], None] | None = None,
        on_error: Callable[[str], None] | None = None,
    ) -> None:
        self._api_key = (api_key or "").strip()
        self._cfg = cfg
        self._on_typed = on_typed
        self._on_status = on_status
        self._on_error = on_error

        self._acc = LiveTranscriptAccumulator(
            language=cfg.language,
            remove_fillers=cfg.remove_fillers,
            smart_formatting=cfg.smart_formatting,
            style_mode=cfg.style_mode,
        )
        self._audio_queue: queue.SimpleQueue[bytes | None] = queue.SimpleQueue()
        self._typing_queue: queue.SimpleQueue[str | None] = queue.SimpleQueue()

        self._protocol: str = "transcribe"
        self._model_used: str = ""
        self._cancelled = False
        self._stopping = False
        self._finish_timeout_s: float = 2.5
        self._error: str | None = None

        self._worker_thread: threading.Thread | None = None
        self._typer_thread: threading.Thread | None = None

    @property
    def model_used(self) -> str:
        return self._model_used

    @property
    def error(self) -> str | None:
        return self._error

    def start_async(self) -> None:
        self._typer_thread = threading.Thread(
            target=self._typer_loop, name="WinFlow-LiveTyper", daemon=True
        )
        self._typer_thread.start()
        self._worker_thread = threading.Thread(
            target=self._connect_and_stream_loop, name="WinFlow-GeminiLive", daemon=True
        )
        self._worker_thread.start()

    def push_pcm16(self, pcm_bytes: bytes) -> None:
        if not self._cancelled and not self._stopping and pcm_bytes:
            self._audio_queue.put(pcm_bytes)

    def _candidate_order(self) -> list[tuple[str, str]]:
        key_hash = hashlib.sha256(self._api_key.encode("utf-8")).hexdigest()[:12]
        with _MODEL_CACHE_LOCK:
            cached = _LAST_WORKING_MODEL.get(key_hash)
        ordered = list(LIVE_MODEL_CANDIDATES)
        if cached and cached in ordered:
            ordered.remove(cached)
            ordered.insert(0, cached)
        return ordered

    def _connect_ws(self) -> tuple[_Rfc6455TlsClient, str, str]:
        path = f"{GEMINI_WS_PATH}?key={self._api_key}"
        sys_instr = _build_live_system_instruction(self._cfg)
        key_hash = hashlib.sha256(self._api_key.encode("utf-8")).hexdigest()[:12]
        last_err = "Could not connect to Gemini Live"

        for model_id, protocol in self._candidate_order():
            if self._cancelled:
                raise RuntimeError("Cancelled")
            ws = None
            try:
                ws = _Rfc6455TlsClient(GEMINI_WS_HOST, path, timeout=6.0)
                if protocol == "transcribe":
                    setup_cfg = {
                        "model": model_id,
                        "inputAudioTranscription": {},
                        "systemInstruction": {"parts": [{"text": sys_instr}]},
                    }
                else:
                    setup_cfg = {
                        "model": model_id,
                        "generationConfig": {"responseModalities": ["AUDIO"]},
                        "inputAudioTranscription": {},
                        "systemInstruction": {"parts": [{"text": "Do not speak or reply. Remain silent."}]},
                    }
                ws.send_text(json.dumps({"setup": setup_cfg}))
                res = ws.recv_msg(timeout=5.0)
                if res is not None and res[0] == "MSG":
                    data = json.loads(res[1])
                    if "setupComplete" in data:
                        with _MODEL_CACHE_LOCK:
                            _LAST_WORKING_MODEL[key_hash] = (model_id, protocol)
                        log.info("Gemini Live connected (%s)", model_id)
                        return ws, model_id, protocol
                last_err = f"{model_id}: unexpected handshake response"
                ws.close()
            except Exception as exc:
                last_err = str(exc) or type(exc).__name__
                if ws is not None:
                    ws.close()
                log.warning("Gemini Live model %s failed: %s", model_id, type(exc).__name__)
        raise RuntimeError(last_err)

    def _send_audio_chunk(self, ws: _Rfc6455TlsClient, pcm_bytes: bytes) -> None:
        b64 = base64.b64encode(pcm_bytes).decode("ascii")
        ws.send_text(
            json.dumps(
                {
                    "realtimeInput": {
                        "audio": {
                            "mimeType": "audio/pcm;rate=16000",
                            "data": b64,
                        }
                    }
                }
            )
        )

    def _handle_server_payload(self, payload: str) -> bool:
        """Parse one server JSON message, emit any new live text, and return True if utterance completed."""
        try:
            data = json.loads(payload)
        except Exception:
            return False

        sc = data.get("serverContent") or {}
        interim_obj = sc.get("interimInputTranscription")
        if interim_obj and isinstance(interim_obj, dict):
            txt = interim_obj.get("text") or ""
            if txt and self._protocol == "transcribe":
                delta = self._acc.feed_interim(txt)
                if delta:
                    self._typing_queue.put(delta)

        final_obj = sc.get("inputTranscription")
        if final_obj and isinstance(final_obj, dict):
            txt = final_obj.get("text") or ""
            if txt:
                if self._protocol == "transcribe":
                    delta = self._acc.feed_final(txt)
                else:
                    delta = self._acc.feed_delta(txt)
                if delta:
                    self._typing_queue.put(delta)

        vad = data.get("voiceActivity") or {}
        return bool(vad.get("type") == "ACTIVITY_END" or sc.get("generationComplete"))

    def _connect_and_stream_loop(self) -> None:
        ws: _Rfc6455TlsClient | None = None
        try:
            ws, model_id, protocol = self._connect_ws()
            if self._cancelled:
                return
            self._model_used = model_id
            self._protocol = protocol

            pending = bytearray()
            got_stop = False
            stream_ended = False
            server_closed = False
            last_send = time.monotonic()
            end_deadline = 0.0
            settle_until = 0.0

            # Single-thread select + SSLSocket.pending() I/O loop:
            # this thread exclusively owns all reads, writes, and close() on ws.
            while not self._cancelled:
                # 1. Drain all currently queued microphone PCM chunks
                if not got_stop:
                    while True:
                        try:
                            item = self._audio_queue.get_nowait()
                        except queue.Empty:
                            break
                        if item is None:
                            got_stop = True
                            break
                        pending.extend(item)

                # 2. Send batched audio frames (~100ms while speaking; up to 16KB bursts on stop)
                now = time.monotonic()
                if pending and (
                    got_stop
                    or len(pending) >= 3200
                    or (now - last_send) >= 0.10
                ):
                    if got_stop:
                        while pending:
                            chunk = bytes(pending[:16000])
                            del pending[:16000]
                            self._send_audio_chunk(ws, chunk)
                    else:
                        self._send_audio_chunk(ws, bytes(pending))
                        pending.clear()
                    last_send = time.monotonic()

                # 3. Signal trailing silence + audioStreamEnd once stop sentinel arrived
                if got_stop and not stream_ended:
                    self._send_audio_chunk(ws, b"\x00" * 10240)
                    ws.send_text(json.dumps({"realtimeInput": {"audioStreamEnd": True}}))
                    stream_ended = True
                    end_deadline = time.monotonic() + self._finish_timeout_s

                # 4. Poll & drain all readable WebSocket messages on this exact same thread
                if ws.has_readable_data(timeout=0.02):
                    while not self._cancelled and ws.has_readable_data(timeout=0.0):
                        res = ws.recv_msg(timeout=0.4)
                        if res is None:
                            break
                        kind, payload = res
                        if kind == "CLOSE":
                            log.info("Gemini Live socket closed (%s)", payload)
                            server_closed = True
                            break
                        if kind == "MSG":
                            done = self._handle_server_payload(payload)
                            if stream_ended and done:
                                cap = time.monotonic() + 0.15
                                settle_until = min(end_deadline, cap) if settle_until == 0.0 else min(settle_until, cap)

                # 5. Exit cleanly once server closed or post-stop wait window elapsed
                if server_closed:
                    break
                if stream_ended:
                    cutoff = settle_until if settle_until > 0.0 else end_deadline
                    if time.monotonic() >= cutoff:
                        break
        except Exception as exc:
            if not self._cancelled:
                self._error = str(exc) or type(exc).__name__
                log.warning("Gemini Live stream error: %s", self._error)
                if self._on_error:
                    try:
                        self._on_error(self._error)
                    except Exception:
                        pass
        finally:
            if ws is not None:
                ws.close()

    def _emit_typed(self, text: str) -> None:
        if not text or self._cancelled:
            return
        if self._on_typed is not None:
            self._on_typed(text)
            return
        type_text_at_cursor(text, wait_for_modifiers=False)

    def _typer_loop(self) -> None:
        pending = ""
        use_real_input = self._on_typed is None
        while not self._cancelled:
            try:
                item = self._typing_queue.get(timeout=0.025)
                if item is None:
                    break
                pending += item
            except queue.Empty:
                pass

            if not pending:
                continue

            if use_real_input and is_modifier_held():
                # User is still holding Alt+X (Push-to-Talk): buffer safely until released
                # so Alt+<char> menu shortcuts never fire in Windows apps.
                continue

            chunk = pending
            pending = ""
            try:
                self._emit_typed(chunk)
            except Exception as exc:
                log.warning("Live type error: %s", exc)

        # Flush remaining text on normal finish (never on cancel)
        if not self._cancelled and pending:
            if use_real_input:
                deadline = time.monotonic() + 0.55
                while time.monotonic() < deadline and is_modifier_held():
                    time.sleep(0.015)
            try:
                self._emit_typed(pending)
            except Exception as exc:
                log.warning("Live final type error: %s", exc)

    def finish_and_flush(self, timeout_s: float = 2.5) -> tuple[str, str | None]:
        """Signal end-of-speech, flush trailing words, type every remaining character, and close."""
        self._finish_timeout_s = timeout_s
        self._stopping = True
        self._audio_queue.put(None)

        # Single I/O thread handles handshake + backlog drain + audioStreamEnd + trailing reads + close()
        if self._worker_thread is not None:
            self._worker_thread.join(timeout=max(5.0, timeout_s + 4.0))

        tail = self._acc.flush_delta()
        if tail:
            self._typing_queue.put(tail)

        self._typing_queue.put(None)
        if self._typer_thread is not None:
            self._typer_thread.join(timeout=1.5)

        return self._acc.full_text, self._error

    def cancel(self) -> None:
        self._cancelled = True
        self._stopping = True
        self._audio_queue.put(None)
        self._typing_queue.put(None)
