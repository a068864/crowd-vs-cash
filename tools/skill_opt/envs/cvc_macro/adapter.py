from tools.skill_opt.envs.common import CvcBaseAdapter


class CvcMacroAdapter(CvcBaseAdapter):
    benchmark_name = "cvc_macro"
    skill_name = "macro-regime"
    seed_skill_relpath = "tools/skill_opt/envs/cvc_macro/skills/seed_SKILL.md"
