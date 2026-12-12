import pathlib, sys
REPO_ROOT = str(pathlib.Path(__file__).resolve().parents[3])
if REPO_ROOT not in sys.path:
    sys.path.insert(0, REPO_ROOT)
