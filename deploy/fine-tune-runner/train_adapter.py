#!/usr/bin/env python3
"""LoRA / DPO training entrypoint invoked by `server.py` on GPU hosts (Unsloth / TRL)."""

from __future__ import annotations

import argparse
import json
from pathlib import Path


def main() -> int:
    parser = argparse.ArgumentParser(description="Train a LoRA or DPO adapter from Sepia JSONL.")
    parser.add_argument("--base-model", required=True)
    parser.add_argument("--method", choices=["lora", "dpo"], default="lora")
    parser.add_argument("--dataset", required=True)
    parser.add_argument("--out", required=True)
    parser.add_argument("--params", default="{}")
    args = parser.parse_args()

    params = json.loads(args.params or "{}")
    epochs = int(params.get("epochs", 2))
    lr = float(params.get("learning_rate", 2e-4 if args.method == "lora" else 5e-5))
    rank = int(params.get("lora_rank", 16))
    max_seq_len = int(params.get("max_seq_len", 4096))

    from datasets import load_dataset  # type: ignore[import-not-found]
    from peft import LoraConfig  # type: ignore[import-not-found]
    from transformers import AutoModelForCausalLM, AutoTokenizer  # type: ignore[import-not-found]
    from trl import DPOConfig, DPOTrainer, SFTConfig, SFTTrainer  # type: ignore[import-not-found]

    tokenizer = AutoTokenizer.from_pretrained(args.base_model)
    if tokenizer.pad_token is None:
        tokenizer.pad_token = tokenizer.eos_token

    model = AutoModelForCausalLM.from_pretrained(args.base_model, device_map="auto")
    peft_cfg = LoraConfig(
        r=rank,
        lora_alpha=rank * 2,
        lora_dropout=0.05,
        bias="none",
        task_type="CAUSAL_LM",
        target_modules=["q_proj", "k_proj", "v_proj", "o_proj", "gate_proj", "up_proj", "down_proj"],
    )

    ds = load_dataset("json", data_files=args.dataset, split="train")
    out_dir = Path(args.out)
    out_dir.mkdir(parents=True, exist_ok=True)

    if args.method == "lora":
        cfg = SFTConfig(
            output_dir=str(out_dir),
            num_train_epochs=epochs,
            learning_rate=lr,
            per_device_train_batch_size=int(params.get("batch_size", 2)),
            gradient_accumulation_steps=int(params.get("grad_accum", 4)),
            max_length=max_seq_len,
            logging_steps=10,
            save_strategy="no",
            bf16=True,
        )
        trainer = SFTTrainer(model=model, args=cfg, train_dataset=ds, processing_class=tokenizer, peft_config=peft_cfg)
    else:
        cfg = DPOConfig(
            output_dir=str(out_dir),
            num_train_epochs=epochs,
            learning_rate=lr,
            per_device_train_batch_size=int(params.get("batch_size", 1)),
            gradient_accumulation_steps=int(params.get("grad_accum", 4)),
            max_length=max_seq_len,
            logging_steps=10,
            save_strategy="no",
            bf16=True,
        )
        trainer = DPOTrainer(model=model, args=cfg, train_dataset=ds, processing_class=tokenizer, peft_config=peft_cfg)

    trainer.train()
    trainer.save_model(str(out_dir))
    tokenizer.save_pretrained(str(out_dir))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
