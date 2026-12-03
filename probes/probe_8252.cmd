@echo off
set ANVIL_SERVER=http://127.0.0.1:8252/v1/chat/completions
python "%~dp0llama_cpp_probe.py"
