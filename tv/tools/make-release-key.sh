#!/bin/sh
set -e
DIR="${PYRO_KEY_DIR:-$HOME/.local/share/pyrovision/keys}"
KEYTOOL="${JAVA_HOME:+$JAVA_HOME/bin/}keytool"
mkdir -p "$DIR"
chmod 700 "$DIR"
if [ -f "$DIR/release.properties" ]; then
    echo "Key already exists: $DIR/release.properties"
    exit 0
fi
PASS=$(head -c 24 /dev/urandom | base64 | tr -dc 'A-Za-z0-9' | head -c 24)
"$KEYTOOL" -genkeypair -noprompt -keystore "$DIR/pyrovision-release.p12" -storetype PKCS12 \
    -storepass "$PASS" -keypass "$PASS" -alias pyrovision -keyalg RSA -keysize 3072 \
    -validity 10000 -dname "CN=Pyrovision TV (local build)"
cat > "$DIR/release.properties" <<EOF
storeFile=pyrovision-release.p12
storePassword=$PASS
keyAlias=pyrovision
keyPassword=$PASS
EOF
chmod 600 "$DIR/release.properties" "$DIR/pyrovision-release.p12"
echo "Created $DIR/pyrovision-release.p12"
