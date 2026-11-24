@echo off
set ANVIL_SERVER=http://127.0.0.1:8268/v1/chat/completions
set ANVIL_HTTP_TIMEOUT_S=290
python "%~dp0llama_cpp_probe.py"
