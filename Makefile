ifeq ($(OS),Windows_NT)
PYTHON ?= .venv/Scripts/python.exe
else
PYTHON ?= .venv/bin/python
endif
HOST ?= 127.0.0.1
PORT ?= 8000

.PHONY: start backend frontend clean

start:
	$(PYTHON) -m backend.server

backend:
	$(PYTHON) -m backend.server --reload

frontend:
	@echo "Serving the frontend and API together via backend.server"
	$(PYTHON) -m backend.server --reload

clean:
	$(PYTHON) scripts/clean.py
