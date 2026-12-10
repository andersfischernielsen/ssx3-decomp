# tlimit.py SECONDS cmd...: run cmd in its own process group; kill the group after SECONDS.
# Exit code is the command's, or 124 with "TIMEOUT" on stderr.
import os, signal, subprocess, sys
secs = float(sys.argv[1])
p = subprocess.Popen(sys.argv[2:], start_new_session=True)
try:
    sys.exit(p.wait(timeout=secs))
except subprocess.TimeoutExpired:
    os.killpg(p.pid, signal.SIGKILL)
    p.wait()
    print(f"TIMEOUT after {secs:.0f}s: {' '.join(sys.argv[2:])}", file=sys.stderr)
    sys.exit(124)
