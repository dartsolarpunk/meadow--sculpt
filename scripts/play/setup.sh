#!/usr/bin/env bash
# Run once by the owner in Google Cloud Shell. Lets the "Upload to a Play test" workflow of this repository, on
# main and started by hand, act as one Google account that has no key and no rights until Play Console gives it some.
# Usage: bash setup.sh PROJECT_ID
set -euo pipefail
P="${1:?Give your Google Cloud project ID}"
REPO=dartsolarpunk/meadow--sculpt; SA="play-upload@$P.iam.gserviceaccount.com"
gcloud services enable androidpublisher.googleapis.com iam.googleapis.com iamcredentials.googleapis.com sts.googleapis.com --project "$P"
gcloud iam service-accounts describe "$SA" --project "$P" >/dev/null 2>&1 ||
  gcloud iam service-accounts create play-upload --display-name "Meadow Sculpt test uploads" --project "$P"
gcloud iam workload-identity-pools describe github --location global --project "$P" >/dev/null 2>&1 ||
  gcloud iam workload-identity-pools create github --location global --display-name "GitHub Actions" --project "$P"
gcloud iam workload-identity-pools providers describe meadow-sculpt --workload-identity-pool github --location global --project "$P" >/dev/null 2>&1 ||
  gcloud iam workload-identity-pools providers create-oidc meadow-sculpt --workload-identity-pool github --location global --project "$P" \
    --issuer-uri "https://token.actions.githubusercontent.com" \
    --attribute-mapping "google.subject=assertion.sub,attribute.repository=assertion.repository" \
    --attribute-condition "assertion.repository=='$REPO' && assertion.ref=='refs/heads/main' && assertion.event_name=='workflow_dispatch'"
POOL=$(gcloud iam workload-identity-pools describe github --location global --project "$P" --format "value(name)")
gcloud iam service-accounts add-iam-policy-binding "$SA" --project "$P" --role roles/iam.workloadIdentityUser \
  --member "principalSet://iam.googleapis.com/$POOL/attribute.repository/$REPO" >/dev/null
echo; echo "Done. Neither line below is a secret. Add both in GitHub under Settings > Secrets and variables > Actions > Variables:"
echo "PLAY_SERVICE_ACCOUNT = $SA"
echo "PLAY_PROVIDER = $POOL/providers/meadow-sculpt"
