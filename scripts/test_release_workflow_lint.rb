# SPDX-License-Identifier: Apache-2.0
require 'minitest/autorun'
require_relative 'release_workflow_lint'

class ReleaseWorkflowLintTest < Minitest::Test
  def workflow
    { 'on' => { 'workflow_dispatch' => nil }, 'permissions' => {}, 'jobs' => {
      'publish' => { 'if' => 'inputs.publish', 'environment' => 'release',
                     'permissions' => { 'id-token' => 'write' },
                     'steps' => [{ 'uses' => "actions/checkout@#{'a' * 40}" }] }
    } }
  end

  def check(doc)
    ReleaseWorkflowLint.check(doc, '.github/workflows/release.yml')
  end

  def test_accepts_publish_guard_and_pin
    assert_empty check(workflow)
  end

  def test_rejects_inherited_permissions
    doc = workflow
    doc['permissions'] = { 'id-token' => 'write' }
    refute_empty check(doc)
  end

  def test_rejects_forbidden_triggers
    %w[pull_request pull_request_target workflow_run issue_comment push].each do |trigger|
      doc = workflow
      doc['on'][trigger] = nil
      refute_empty check(doc), trigger
    end
  end

  def test_rejects_missing_or_bypassable_guard
    [nil, 'always()', 'inputs.publish || true'].each do |condition|
      doc = workflow
      doc['jobs']['publish']['if'] = condition
      refute_empty check(doc)
    end
  end

  def test_rejects_unpinned_action_and_reusable_workflow
    doc = workflow
    doc['jobs']['publish']['steps'][0]['uses'] = 'actions/checkout@v4'
    doc['jobs']['other'] = { 'uses' => 'example/repo/.github/workflows/a.yml@main' }
    assert_equal 2, check(doc).size
  end

  def test_environment_and_oidc_each_require_guard
    %w[environment permissions].each do |key|
      doc = workflow
      doc['jobs']['publish'].delete(key)
      doc['jobs']['publish'].delete('if')
      refute_empty check(doc)
    end
  end
end
