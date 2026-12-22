
import sys
from huggingface_hub import snapshot_download
repo, rev, out = sys.argv[1], (sys.argv[2] or None), sys.argv[3]
snapshot_download(repo_id=repo, revision=rev, local_dir=out, allow_patterns=['*.json', '*.safetensors', '*.model', '*.txt', '*.jinja', 'tokenizer*'])
print('done', flush=True)
