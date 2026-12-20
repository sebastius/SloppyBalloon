"""Makes the test setup's MAS keys once, into the matrix-secrets volume (runs in the Synapse
image, which has Python with cryptography), and Synapse's signing key."""
import os
import secrets
import subprocess

from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric import ec, rsa

out = "/secrets/mas-secrets.yaml"
if not os.path.exists(out):
    def pem(key):
        return key.private_bytes(
            serialization.Encoding.PEM,
            serialization.PrivateFormat.PKCS8,
            serialization.NoEncryption(),
        ).decode()

    keys = [rsa.generate_private_key(65537, 2048), ec.generate_private_key(ec.SECP256R1())]
    lines = ["secrets:", f"  encryption: {secrets.token_hex(32)}", "  keys:"]
    for key in keys:
        lines.append("    - key: |")
        lines += ["        " + line for line in pem(key).strip().splitlines()]
    with open(out, "w") as f:
        f.write("\n".join(lines) + "\n")
    print("made", out)

if not os.path.exists("/data/signing.key"):
    subprocess.run(
        ["python", "-m", "synapse.app.homeserver", "--config-path", "/conf/homeserver.yaml",
         "--generate-keys"],
        check=True,
    )
    print("made the signing key")
