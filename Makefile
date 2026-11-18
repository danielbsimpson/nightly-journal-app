ifeq ($(OS),Windows_NT)
PYTHON ?= .venv/Scripts/python.exe
else
PYTHON ?= .venv/bin/python
endif
HOST ?= 127.0.0.1
PORT ?= 8000

.PHONY: start backend frontend clean

start:
	$(PYTHON) -m uvicorn backend.main:app --host $(HOST) --port $(PORT)

backend:
	$(PYTHON) -m uvicorn backend.main:app --reload --host $(HOST) --port $(PORT)

frontend:
	@echo "Serving the frontend and API together at http://$(HOST):$(PORT)"
	$(PYTHON) -m uvicorn backend.main:app --reload --host $(HOST) --port $(PORT)

clean:
	$(PYTHON) scripts/clean.py
