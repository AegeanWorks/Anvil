@echo off
setlocal
rem Local-only inference server for anvil's real probe. No network or API keys.
if "%ANVIL_MODEL%"=="" set "ANVIL_MODEL=C:\Users\Yunus-Emre\.cache\brain\models\SmolLM2-135M-Instruct-Q8_0.gguf"
if "%ANVIL_LLAMA_CLI%"=="" set "ANVIL_LLAMA_CLI=C:\Users\Yunus-Emre\Desktop\portable_agent_kit\projects\modelduck\engines\bin\llama.cpp-cpu\llama-server.exe"
set "MODEL=%ANVIL_MODEL%"
set "CLI=%ANVIL_LLAMA_CLI%"
if not exist "%MODEL%" (
  echo Why: model not found: %MODEL%
  echo Fix: set MODEL to a local GGUF path, or place SmolLM2-135M-Instruct-Q8_0.gguf there.
  exit /b 2
)
if not exist "%CLI%" (
  echo Why: llama-server.exe not found: %CLI%
  echo Fix: run ModelDuck's `npm run engines:install`, then set CLI to the binary path.
  exit /b 2
)
echo Starting local llama.cpp server on 127.0.0.1:8089 ...
"%CLI%" -m "%MODEL%" --host 127.0.0.1 --port 8089 -t 4 --no-webui -c 1024
