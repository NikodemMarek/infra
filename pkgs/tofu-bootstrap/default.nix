{
  writeShellApplication,
  awscli2,
  bws-project,
  infra-tofu,
  jq,
}:
# Creates the state bucket that the S3 backend of tofu/main.tf needs before
# `tofu init`, then initializes OpenTofu in the current directory and imports the
# bucket into the state. Idempotent; versioning and access are enforced by the
# first `tofu apply` (tofu/state.tf).
writeShellApplication {
  name = "tofu-bootstrap";
  runtimeInputs = [awscli2 bws-project infra-tofu jq];
  text = ''
    bucket=tofu-state
    namespace=frsqgnv1edf0
    region=eu-frankfurt-1

    secrets=$(bws-project tofu)
    AWS_ACCESS_KEY_ID=$(printf '%s' "$secrets" | jq -r '.aws_access_key_id // empty')
    AWS_SECRET_ACCESS_KEY=$(printf '%s' "$secrets" | jq -r '.aws_secret_access_key // empty')
    unset secrets
    if [ -z "$AWS_ACCESS_KEY_ID" ] || [ -z "$AWS_SECRET_ACCESS_KEY" ]; then
      echo "missing aws_access_key_id or aws_secret_access_key in bws project tofu" >&2
      exit 1
    fi
    export AWS_ACCESS_KEY_ID AWS_SECRET_ACCESS_KEY AWS_DEFAULT_REGION=$region
    # OCI's S3-compatible API rejects the AWS SDK's default checksums
    export AWS_REQUEST_CHECKSUM_CALCULATION=when_required AWS_RESPONSE_CHECKSUM_VALIDATION=when_required
    export AWS_ENDPOINT_URL_S3="https://$namespace.compat.objectstorage.$region.oraclecloud.com"

    if ! aws s3api head-bucket --bucket "$bucket" 2>/dev/null; then
      aws s3api create-bucket --bucket "$bucket"
    fi

    infra-tofu init

    # a missing state file makes `state list` fail
    state=$(infra-tofu state list 2>/dev/null || true)
    if ! grep -qx 'oci_objectstorage_bucket.tofu_state' <<<"$state"; then
      infra-tofu import oci_objectstorage_bucket.tofu_state "n/$namespace/b/$bucket"
    fi
  '';
}
