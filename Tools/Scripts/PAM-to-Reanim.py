"""Compatibility entry point for the PAM converter."""
from pathlib import Path
import runpy

if __name__ == "__main__":
    runpy.run_path(str(Path(__file__).parent / "pam2reanim" / Path(__file__).name), run_name="__main__")
