"""Run the compiler as `python -m mist`, the same as the `mist` command."""

import sys

from mist import main

if __name__ == "__main__":
    sys.exit(main())
