provider "tailscale" {}

locals {
  tailnet_device_tags = {
    geralt = ["tag:server"]
    regis  = ["tag:server"]
    triss  = ["tag:server"]
    yenn   = ["tag:management", "tag:manual-deploy"]
  }
}

data "tailscale_device" "tagged" {
  for_each = local.tailnet_device_tags
  hostname = each.key
}

resource "tailscale_device_tags" "tagged" {
  for_each  = local.tailnet_device_tags
  device_id = data.tailscale_device.tagged[each.key].node_id
  tags      = each.value
}

resource "tailscale_acl" "policy" {
  acl = file("${path.module}/tailscale-policy.json")
}

resource "tailscale_dns_configuration" "dns" {
  magic_dns          = true
  override_local_dns = false
}
